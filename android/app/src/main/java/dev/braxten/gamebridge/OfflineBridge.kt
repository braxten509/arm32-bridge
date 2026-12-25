// Offline vault controller for both converted Android games (via ContentProvider IPC) and iPhone games.
// Used by BackupWriter.kt, BackupRestore.kt, and OfflineSheet.kt. Uses OfflineVaultArchive.kt and Backups.kt.
// Main parts: mode/readiness/status models, Android provider IPC, iPhone local vault store, and backup streaming.

package dev.braxten.gamebridge

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.nio.charset.StandardCharsets
import java.security.MessageDigest

/** Active offline behavior for one game. */
enum class OfflineMode(
    val wireName: String,
    val label: String,
) {
    Off("off", "Off"),
    Record("record", "Record"),
    Offline("offline", "Offline Play"),
    ;

    companion object {
        fun fromWire(value: String?): OfflineMode =
            when (value?.trim()?.lowercase()) {
                "record" -> Record
                "offline" -> Offline
                else -> Off
            }
    }
}

/** Plain readiness state reported for a game's offline vault. */
enum class OfflineReadiness(
    val label: String,
) {
    NotConfigured("Not set up"),
    Ready("Ready"),
    MissingOptionalArt("Missing optional art"),
    Blocked("Needs attention"),
    ;

    companion object {
        fun fromWire(value: String?): OfflineReadiness =
            when (value?.trim()?.lowercase()) {
                "ready" -> Ready
                "playable_missing_optional_art" -> MissingOptionalArt
                "blocked" -> Blocked
                else -> NotConfigured
            }
    }
}

/** One structured diagnostic finding reported by the game's offline engine. */
class OfflineIssue(
    val kind: String,
    val target: String,
    val detail: String,
    val blocking: Boolean,
)

/** Snapshot of one game's offline vault, crawler counts, and diagnostics. */
class OfflineStatus(
    val supported: Boolean,
    val mode: OfflineMode,
    val readiness: OfflineReadiness,
    val gameFamily: String?,
    val hasEmbeddedPack: Boolean,
    val networkReminderPending: Boolean,
    val autoOfflineDisabled: Boolean = false,
    val autoSwitchedOffline: Boolean = false,
    val gameOpen: Boolean = false,
    val providerReportsAutoState: Boolean = false,
    val vaultEntries: Int,
    val vaultBytes: Long,
    val lastRecordedAt: Long,
    val crawlerRunning: Boolean,
    val crawlTotal: Int,
    val crawlDone: Int,
    val crawlPending: Int,
    val crawlAlreadyInApk: Int,
    val crawlServerGone: Int,
    val crawlFailedRetryable: Int,
    val issues: List<OfflineIssue>,
) {
    val hasSavedData get() = vaultEntries > 0 || hasEmbeddedPack || vaultBytes > 0L

    /** Number of catalog URLs already resolved (saved, bundled in APK, or confirmed gone). */
    val crawlChecked get() = (crawlDone + crawlAlreadyInApk + crawlServerGone).coerceAtMost(crawlTotal)

    /** True when new vault files were recorded within the last 15 seconds. */
    val isRecentlyRecording: Boolean
        get() {
            if (mode != OfflineMode.Record || lastRecordedAt <= 0L) return false
            val ageSeconds = System.currentTimeMillis() / 1000L - lastRecordedAt
            return ageSeconds in 0L..15L
        }

    /** True while either the background crawler or live game recording is actively saving data. */
    val isActivelyDownloading get() = crawlerRunning || isRecentlyRecording

    /** True when saved data exists and there are no pending, failed, active, or blocking gaps. */
    val isLikelyFinished: Boolean
        get() =
            hasSavedData &&
                !crawlerRunning &&
                crawlPending == 0 &&
                crawlFailedRetryable == 0 &&
                !isRecentlyRecording &&
                readiness != OfflineReadiness.Blocked

    companion object {
        fun unsupported(): OfflineStatus =
            OfflineStatus(
                supported = false,
                mode = OfflineMode.Off,
                readiness = OfflineReadiness.NotConfigured,
                gameFamily = null,
                hasEmbeddedPack = false,
                networkReminderPending = false,
                vaultEntries = 0,
                vaultBytes = 0L,
                lastRecordedAt = 0L,
                crawlerRunning = false,
                crawlTotal = 0,
                crawlDone = 0,
                crawlPending = 0,
                crawlAlreadyInApk = 0,
                crawlServerGone = 0,
                crawlFailedRetryable = 0,
                issues = emptyList(),
            )
    }
}

/**
 * Talks to converted Android games over their certificate-pinned `GameBridgeOfflineProvider`, and
 * manages iPhone games' `<home>/gamebridge-offline/` folders directly inside Game Bridge's storage.
 */
object OfflineBridge {
    private const val AUTHORITY_SUFFIX = ".gamebridge.offline"
    private const val VAULT_FOLDER_NAME = "gamebridge-offline"
    private const val STREAM_BUFFER_BYTES = 64 * 1024
    private val importLock = Any()

    /** True when `game` can use the Offline Play panel (installed converted Android game or unpacked iPhone game). */
    fun supportsGame(
        context: Context,
        game: Game,
    ): Boolean =
        if (game.action == Action.PlayIphone) {
            game.file != null
        } else {
            resolveProviderAuthority(context, game.packageName) != null
        }

    /** Returns the package whose Android App Info / Network permission screen controls `game`. */
    fun networkSettingsPackage(
        context: Context,
        game: Game,
    ): String = if (game.action == Action.PlayIphone) context.packageName else game.packageName

    /** Opens Android App Info for the exact package controlling `game`'s Network permission. */
    fun openNetworkPermissions(
        context: Context,
        game: Game,
    ) {
        val targetPackage = networkSettingsPackage(context, game)
        val intent =
            Intent(
                Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                Uri.fromParts("package", targetPackage, null),
            ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        context.startActivity(intent)
    }

    /** Best-effort check of whether `INTERNET` is currently granted to the package controlling `game`. */
    fun isNetworkGranted(
        context: Context,
        game: Game,
    ): Boolean {
        val targetPackage = networkSettingsPackage(context, game)
        return context.packageManager.checkPermission(Manifest.permission.INTERNET, targetPackage) ==
            PackageManager.PERMISSION_GRANTED
    }

    /** Reads the latest offline mode, vault stats, crawl progress, and diagnostics for `game`. */
    fun queryStatus(
        context: Context,
        game: Game,
    ): OfflineStatus {
        if (game.action == Action.PlayIphone) {
            val home = iphoneHomeFolder(context, game) ?: return OfflineStatus.unsupported()
            return readLocalVaultStatus(File(home, VAULT_FOLDER_NAME))
        }
        return queryAndroidStatus(context, game.packageName)
    }

    /** Switches `game` between `Off`, `Record`, and `Offline Play`, returning the refreshed status. */
    fun setMode(
        context: Context,
        game: Game,
        mode: OfflineMode,
        manualUserChoice: Boolean = false,
        autoSwitched: Boolean = false,
    ): OfflineStatus {
        if (game.action == Action.PlayIphone) {
            val home = iphoneHomeFolder(context, game) ?: return OfflineStatus.unsupported()
            val vaultFolder = File(home, VAULT_FOLDER_NAME)
            writeLocalVaultMode(vaultFolder, mode, manualUserChoice, autoSwitched)
            return readLocalVaultStatus(vaultFolder)
        }
        val authority = resolveProviderAuthority(context, game.packageName) ?: return OfflineStatus.unsupported()
        val extras =
            Bundle().apply {
                putBoolean("manual", manualUserChoice)
                putBoolean("auto_switched", autoSwitched)
            }
        val reply =
            runCatching {
                context.contentResolver.call(providerUri(authority), "set_mode", mode.wireName, extras)
            }.getOrNull() ?: return queryAndroidStatus(context, game.packageName)
        return parseStatusJson(
            raw = reply.getString("json"),
            crawlerRunning = reply.getBoolean("crawler_running", false),
            gameOpen = reply.getBoolean("game_open", false),
        )
    }

    /** Switches an iPhone game's local vault from Record to Offline Play on clean exit if capture looks complete. */
    fun tryAutoSwitchLocalVault(vaultFolder: File): Boolean {
        val status = readLocalVaultStatus(vaultFolder)
        if (status.mode != OfflineMode.Record || status.autoOfflineDisabled) return false
        if (!status.hasSavedData || status.readiness == OfflineReadiness.Blocked) return false
        writeLocalVaultMode(vaultFolder, OfflineMode.Offline, manualUserChoice = false, autoSwitched = true)
        return true
    }

    /** Starts or resumes background catalog art downloading for an Android game. */
    fun startCrawl(
        context: Context,
        game: Game,
    ): Boolean {
        if (game.action == Action.PlayIphone) return false
        val authority = resolveProviderAuthority(context, game.packageName) ?: return false
        val reply =
            runCatching {
                context.contentResolver.call(providerUri(authority), "start_crawl", null, null)
            }.getOrNull()
        return reply?.getBoolean("ok", false) == true
    }

    /** Pauses background catalog art downloading for an Android game. */
    fun pauseCrawl(
        context: Context,
        game: Game,
    ): Boolean {
        if (game.action == Action.PlayIphone) return false
        val authority = resolveProviderAuthority(context, game.packageName) ?: return false
        val reply =
            runCatching {
                context.contentResolver.call(providerUri(authority), "pause_crawl", null, null)
            }.getOrNull()
        return reply?.getBoolean("ok", false) == true
    }

    /** Retries failed retryable catalog downloads for an Android game. */
    fun retryCrawl(
        context: Context,
        game: Game,
    ): Boolean {
        if (game.action == Action.PlayIphone) return false
        val authority = resolveProviderAuthority(context, game.packageName) ?: return false
        val reply =
            runCatching {
                context.contentResolver.call(providerUri(authority), "retry_crawl", null, null)
            }.getOrNull()
        return reply?.getBoolean("ok", false) == true
    }

    /** Exports `game`'s offline vault archive directly to a picked document URI. */
    fun exportPackToUri(
        context: Context,
        game: Game,
        targetUri: Uri,
    ): Result<Long> =
        runCatching {
            if (game.action == Action.PlayIphone) {
                val home = iphoneHomeFolder(context, game) ?: error("iPhone game folder is missing.")
                val vaultFolder = File(home, VAULT_FOLDER_NAME)
                if (!vaultFolder.isDirectory) error("No saved offline data to export yet.")
                context.contentResolver.openOutputStream(targetUri, "wt")!!.use { output ->
                    OfflineVaultArchive.exportFolderToStream(vaultFolder, output).first
                }
            } else {
                exportAndroidVaultToDocument(context, game.packageName, targetUri).first
            }
        }

    /** Imports an offline vault pack from a picked document URI into `game`. */
    fun importPackFromUri(
        context: Context,
        game: Game,
        sourceUri: Uri,
    ): Result<OfflineStatus> =
        runCatching {
            if (game.action == Action.PlayIphone) {
                val home = iphoneHomeFolder(context, game) ?: error("iPhone game folder is missing.")
                val vaultFolder = File(home, VAULT_FOLDER_NAME)
                context.contentResolver.openInputStream(sourceUri)!!.use { input ->
                    OfflineVaultArchive.importStreamToFolder(input, vaultFolder)
                }
                readLocalVaultStatus(vaultFolder)
            } else {
                importAndroidVaultFromDocument(context, game.packageName, sourceUri, expectedHash = null)
                queryAndroidStatus(context, game.packageName)
            }
        }

    /** True when a converted Android game has an offline vault worth including in Game Bridge Backups. */
    fun hasAndroidVaultToBackUp(
        context: Context,
        packageName: String,
    ): Boolean {
        val status = queryAndroidStatus(context, packageName)
        return status.supported && (status.vaultEntries > 0 || status.mode != OfflineMode.Off)
    }

    /** Streams a converted Android game's offline vault to `targetUri`, returning `(bytes, sha256Hex)`. */
    fun exportAndroidVaultToDocument(
        context: Context,
        packageName: String,
        targetUri: Uri,
        onBytes: (Long) -> Unit = {},
    ): Pair<Long, String> {
        val authority =
            resolveProviderAuthority(context, packageName)
                ?: throw IllegalStateException("Offline helper is unavailable for $packageName.")
        val exportUri = Uri.parse("content://$authority/vault/export")
        val digest = MessageDigest.getInstance("SHA-256")
        var total = 0L
        try {
            val descriptor =
                context.contentResolver.openFileDescriptor(exportUri, "r")
                    ?: throw IllegalStateException("Could not open offline vault for export.")
            descriptor.use { parcel ->
                java.io.FileInputStream(parcel.fileDescriptor).use { input ->
                    context.contentResolver.openOutputStream(targetUri, "wt")!!.use { output ->
                        val buffer = ByteArray(STREAM_BUFFER_BYTES)
                        while (true) {
                            val count = input.read(buffer)
                            if (count < 0) break
                            output.write(buffer, 0, count)
                            digest.update(buffer, 0, count)
                            total += count.toLong()
                            onBytes(count.toLong())
                        }
                        output.flush()
                    }
                }
            }
        } finally {
            runCatching { context.contentResolver.call(providerUri(authority), "cleanup_export", null, null) }
        }
        return total to OfflineVaultArchive.digestHex(digest)
    }

    /** Streams a backup or exported vault archive into a converted Android game and commits it atomically. */
    fun importAndroidVaultFromDocument(
        context: Context,
        packageName: String,
        sourceUri: Uri,
        expectedHash: String?,
        onBytes: (Long) -> Unit = {},
    ) {
        synchronized(importLock) {
            val authority =
                resolveProviderAuthority(context, packageName)
                    ?: throw IllegalStateException("Offline helper is unavailable for $packageName.")
            val importUri = Uri.parse("content://$authority/vault/import")
            val digest = MessageDigest.getInstance("SHA-256")
            var opened = false
            try {
                val descriptor =
                    context.contentResolver.openFileDescriptor(importUri, "wt")
                        ?: throw IllegalStateException("Could not open offline vault for import.")
                opened = true
                descriptor.use { parcel ->
                    java.io.FileOutputStream(parcel.fileDescriptor).use { output ->
                        context.contentResolver.openInputStream(sourceUri)!!.use { input ->
                            val buffer = ByteArray(STREAM_BUFFER_BYTES)
                            while (true) {
                                val count = input.read(buffer)
                                if (count < 0) break
                                output.write(buffer, 0, count)
                                digest.update(buffer, 0, count)
                                onBytes(count.toLong())
                            }
                            output.flush()
                        }
                    }
                }
                val actualHash = OfflineVaultArchive.digestHex(digest)
                if (expectedHash != null && !actualHash.equals(expectedHash, ignoreCase = true)) {
                    throw IllegalStateException("Offline vault backup is damaged (checksum mismatch).")
                }
                val reply =
                    context.contentResolver.call(providerUri(authority), "commit_import", actualHash, null)
                        ?: throw IllegalStateException("Offline vault commit failed.")
                if (!reply.getBoolean("ok", false)) {
                    throw IllegalStateException("Offline vault import was rejected.")
                }
            } catch (failure: Throwable) {
                if (opened) {
                    runCatching { context.contentResolver.call(providerUri(authority), "cancel_import", null, null) }
                }
                throw failure
            }
        }
    }

    private fun queryAndroidStatus(
        context: Context,
        packageName: String,
    ): OfflineStatus {
        val authority = resolveProviderAuthority(context, packageName) ?: return OfflineStatus.unsupported()
        val reply =
            runCatching {
                context.contentResolver.call(providerUri(authority), "status", null, null)
            }.getOrNull() ?: return OfflineStatus.unsupported()
        return parseStatusJson(
            raw = reply.getString("json"),
            crawlerRunning = reply.getBoolean("crawler_running", false),
            gameOpen = reply.getBoolean("game_open", false),
        )
    }

    private fun resolveProviderAuthority(
        context: Context,
        packageName: String,
    ): String? {
        if (packageName.isBlank()) return null
        val authority = "$packageName$AUTHORITY_SUFFIX"
        val info =
            runCatching {
                context.packageManager.resolveContentProvider(
                    authority,
                    PackageManager.ComponentInfoFlags.of(0),
                )
            }.getOrNull() ?: return null
        if (info.packageName != packageName) return null
        val targetDigests = packageCertificateDigests(context, packageName)
        if (targetDigests.isEmpty()) return null
        val trustedDigests =
            Signing.existingCertificateDigests(context) + packageCertificateDigests(context, context.packageName)
        return authority.takeIf { targetDigests.any { digest -> digest in trustedDigests } }
    }

    internal fun packageCertificateDigests(
        context: Context,
        packageName: String,
    ): Set<String> {
        val info =
            runCatching {
                context.packageManager.getPackageInfo(
                    packageName,
                    PackageManager.PackageInfoFlags.of(PackageManager.GET_SIGNING_CERTIFICATES.toLong()),
                )
            }.getOrNull() ?: return emptySet()
        val signingInfo = info.signingInfo ?: return emptySet()
        val signatures =
            buildList {
                signingInfo.signingCertificateHistory?.let(::addAll)
                signingInfo.apkContentsSigners?.let(::addAll)
            }
        return signatures.mapTo(HashSet()) { signature ->
            val digest = MessageDigest.getInstance("SHA-256")
            digest.update(signature.toByteArray())
            OfflineVaultArchive.digestHex(digest)
        }
    }

    private fun providerUri(authority: String): Uri = Uri.parse("content://$authority")

    private fun iphoneHomeFolder(
        context: Context,
        game: Game,
    ): File? {
        val folderName = game.file?.nameWithoutExtension?.takeIf { it.isNotBlank() } ?: return null
        return File(Backups.iosHomes(context), folderName)
    }

    private fun writeLocalVaultMode(
        vaultFolder: File,
        mode: OfflineMode,
        manualUserChoice: Boolean,
        autoSwitched: Boolean,
    ) {
        vaultFolder.mkdirs()
        val configFile = File(vaultFolder, "config.json")
        val json =
            runCatching { JSONObject(configFile.readText(StandardCharsets.UTF_8)) }.getOrNull()
                ?: JSONObject().put("version", 1)
        val previous = OfflineMode.fromWire(json.optString("mode"))
        val hasSavedData = File(vaultFolder, "blobs").listFiles()?.any { it.isFile } == true
        var autoOfflineDisabled = json.optBoolean("auto_offline_disabled", false)
        var autoSwitchedOffline = json.optBoolean("auto_switched_offline", false)
        if (autoSwitched && (previous != OfflineMode.Record || autoOfflineDisabled)) return
        if (manualUserChoice) {
            when (mode) {
                OfflineMode.Record -> {
                    if (previous == OfflineMode.Offline || autoSwitchedOffline || hasSavedData) {
                        autoOfflineDisabled = true
                    }
                    autoSwitchedOffline = false
                }

                OfflineMode.Offline -> {
                    autoSwitchedOffline = false
                }

                OfflineMode.Off -> {
                    autoSwitchedOffline = false
                    if (!hasSavedData) autoOfflineDisabled = false
                }
            }
        } else if (autoSwitched && mode == OfflineMode.Offline) {
            autoSwitchedOffline = true
        }
        json.put("mode", mode.wireName)
        json.put("auto_offline_disabled", autoOfflineDisabled)
        json.put("auto_switched_offline", autoSwitchedOffline)
        if (previous == OfflineMode.Record && mode == OfflineMode.Offline) {
            json.put("network_reminder_pending", true)
        } else if (mode == OfflineMode.Off) {
            json.put("network_reminder_pending", false)
        }
        val temporary = File(vaultFolder, "config.json.tmp")
        temporary.writeText(json.toString(2), StandardCharsets.UTF_8)
        if (!temporary.renameTo(configFile)) {
            configFile.writeText(json.toString(2), StandardCharsets.UTF_8)
            temporary.delete()
        }
    }

    private fun readLocalVaultStatus(vaultFolder: File): OfflineStatus {
        val config =
            runCatching { JSONObject(File(vaultFolder, "config.json").readText(StandardCharsets.UTF_8)) }.getOrNull()
        val mode = OfflineMode.fromWire(config?.optString("mode"))
        val family = config?.optString("game_family")?.takeIf { it.isNotBlank() && it != "null" }
        val reminder = config?.optBoolean("network_reminder_pending", false) == true
        val autoOfflineDisabled = config?.optBoolean("auto_offline_disabled", false) == true
        val autoSwitchedOffline = config?.optBoolean("auto_switched_offline", false) == true

        val blobsFolder = File(vaultFolder, "blobs")
        var blobBytes = 0L
        var blobCount = 0
        var latestModifiedMillis = File(vaultFolder, "index.bin").takeIf { it.isFile }?.lastModified() ?: 0L
        if (blobsFolder.isDirectory) {
            blobsFolder.listFiles()?.forEach { file ->
                if (file.isFile) {
                    blobCount++
                    blobBytes += file.length()
                    if (file.lastModified() > latestModifiedMillis) {
                        latestModifiedMillis = file.lastModified()
                    }
                }
            }
        }

        val diagnosticsJson =
            runCatching {
                JSONObject(File(vaultFolder, "diagnostics.json").readText(StandardCharsets.UTF_8))
            }.getOrNull()
        val issues = parseIssues(diagnosticsJson?.optJSONArray("issues"))
        val hasBlocker = issues.any { it.blocking }
        val hasOptionalMissing = issues.any { !it.blocking && it.kind == "server_gone" }
        val readiness =
            when {
                blobCount == 0 && family == null -> OfflineReadiness.NotConfigured
                hasBlocker -> OfflineReadiness.Blocked
                hasOptionalMissing -> OfflineReadiness.MissingOptionalArt
                else -> OfflineReadiness.Ready
            }
        return OfflineStatus(
            supported = true,
            mode = mode,
            readiness = readiness,
            gameFamily = family,
            hasEmbeddedPack = false,
            networkReminderPending = reminder,
            autoOfflineDisabled = autoOfflineDisabled,
            autoSwitchedOffline = autoSwitchedOffline,
            gameOpen = false,
            providerReportsAutoState = true,
            vaultEntries = blobCount,
            vaultBytes = blobBytes,
            lastRecordedAt = latestModifiedMillis / 1000L,
            crawlerRunning = false,
            crawlTotal = 0,
            crawlDone = 0,
            crawlPending = 0,
            crawlAlreadyInApk = 0,
            crawlServerGone = 0,
            crawlFailedRetryable = 0,
            issues = issues,
        )
    }

    private fun parseStatusJson(
        raw: String?,
        crawlerRunning: Boolean,
        gameOpen: Boolean,
    ): OfflineStatus {
        val json = runCatching { JSONObject(raw.orEmpty()) }.getOrNull() ?: return OfflineStatus.unsupported()
        val crawl = json.optJSONObject("crawl")
        val diagnostics = json.optJSONObject("diagnostics")
        val family = json.optString("game_family").takeIf { it.isNotBlank() && it != "null" }
        return OfflineStatus(
            supported = true,
            mode = OfflineMode.fromWire(json.optString("mode")),
            readiness = OfflineReadiness.fromWire(json.optString("readiness")),
            gameFamily = family,
            hasEmbeddedPack = json.optBoolean("has_embedded_pack", false),
            networkReminderPending = json.optBoolean("network_reminder_pending", false),
            autoOfflineDisabled = json.optBoolean("auto_offline_disabled", false),
            autoSwitchedOffline = json.optBoolean("auto_switched_offline", false),
            gameOpen = gameOpen,
            providerReportsAutoState = json.has("auto_offline_disabled"),
            vaultEntries = json.optInt("vault_entries", 0),
            vaultBytes = json.optLong("vault_bytes", 0L),
            lastRecordedAt = json.optLong("last_recorded_at", 0L),
            crawlerRunning = crawlerRunning,
            crawlTotal = crawl?.optInt("total", 0) ?: 0,
            crawlDone = crawl?.optInt("done", 0) ?: 0,
            crawlPending = crawl?.optInt("pending", 0) ?: 0,
            crawlAlreadyInApk = crawl?.optInt("already_in_apk", 0) ?: 0,
            crawlServerGone = crawl?.optInt("server_gone", 0) ?: 0,
            crawlFailedRetryable = crawl?.optInt("failed_retryable", 0) ?: 0,
            issues = parseIssues(diagnostics?.optJSONArray("issues")),
        )
    }

    private fun parseIssues(array: JSONArray?): List<OfflineIssue> {
        if (array == null) return emptyList()
        val result = ArrayList<OfflineIssue>(array.length())
        for (index in 0 until array.length()) {
            val item = array.optJSONObject(index) ?: continue
            result +=
                OfflineIssue(
                    kind = item.optString("kind", ""),
                    target = item.optString("target", ""),
                    detail = item.optString("detail", ""),
                    blocking = item.optBoolean("blocking", false),
                )
        }
        return result
    }
}
