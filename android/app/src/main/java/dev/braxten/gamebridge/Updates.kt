// Keeps Game Bridge itself up to date: finds a newer release on GitHub, downloads it and installs it.
//
// Used by MainActivity.kt (start and leaving the app), MainScreen.kt (Refresh and the bar), LicensesPage.kt (the switch's
// link) and UpdateJob.kt (the daily check). Uses Installer.kt to install, and Backups.kt and Conversions.kt to
// see whether the app is busy.
//
// Main parts: Updates (settings, schedule, check, download, install), GitHub (the requests), and the two
// things on the main screen, UpdateBar and UpdatesLink.

package dev.braxten.gamebridge

import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.ComponentName
import android.content.Context
import android.net.NetworkCapabilities
import android.util.Log
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.concurrent.atomic.AtomicBoolean

private const val TAG = "GameBridgeUpdate"

/** Finds, downloads and installs newer versions of this app. Settings and what is waiting survive a restart. */
object Updates {
    /** The newer version that is downloaded, checked and waiting to be installed; null when there is none. */
    var ready by mutableStateOf<String?>(null)
        private set

    /** Whether an install the user asked for is under way. */
    var installing by mutableStateOf(false)
        private set

    /** The switch controls scheduled checks and unattended installs. */
    var enabled by mutableStateOf(true)
        private set

    private var offer by mutableStateOf<Release?>(null)
    internal val available get() = offer?.version
    internal var checking by mutableStateOf(false)
        private set
    internal var downloading by mutableStateOf(false)
        private set

    internal const val CHECK_JOB_ID = 4202
    internal const val INSTALL_JOB_ID = 4203
    private const val ENABLED = "enabled"
    private const val READY_VERSION = "ready_version"

    /** The version that was already installed by itself once: if that failed, only the user's tap tries again. */
    private const val TRIED_VERSION = "tried_version"

    /** A version whose file turned out not to be a newer Game Bridge: never downloaded again. */
    private const val REFUSED_VERSION = "refused_version"
    private const val DAY_MILLIS = 24L * 60L * 60L * 1000L

    /** Held by whoever checks, downloads or installs: one at a time. */
    private val working = AtomicBoolean(false)

    /** Goes on when the screen is rebuilt, so an install's answer is never lost. */
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    private fun preferences(context: Context) = context.getSharedPreferences("updates", Context.MODE_PRIVATE)

    private fun folder(context: Context) = File(context.filesDir, "updates")

    private fun apk(
        context: Context,
        version: String,
    ) = File(folder(context), "$version.apk")

    internal fun installedVersion(context: Context): String =
        context.packageManager.getPackageInfo(context.packageName, 0).versionName ?: "0"

    /** Reads the saved state, forgets an update that is installed by now, and schedules the daily check. */
    fun start(context: Context) {
        val saved = preferences(context)
        enabled = saved.getBoolean(ENABLED, true)
        val version = saved.getString(READY_VERSION, null)
        val waiting =
            version != null && isNewer(version, installedVersion(context)) && apk(context, version).isFile
        if (version != null && !waiting) {
            saved.edit().remove(READY_VERSION).apply()
            // Only that file: a newer version may be downloading into the same folder.
            apk(context, version).delete()
        }
        ready = version.takeIf { waiting && enabled }
        schedule(context)
    }

    fun setEnabled(
        context: Context,
        on: Boolean,
    ) {
        preferences(context).edit().putBoolean(ENABLED, on).apply()
        start(context)
    }

    /** One check a day, on Wi-Fi; none when the switch is off. */
    private fun schedule(context: Context) {
        val scheduler = context.getSystemService(JobScheduler::class.java) ?: return
        if (!enabled) {
            scheduler.cancel(CHECK_JOB_ID)
            scheduler.cancel(INSTALL_JOB_ID)
            return
        }
        // Left alone when it is there, so opening the app doesn't push back its next run.
        val existing = scheduler.getPendingJob(CHECK_JOB_ID)
        if (existing?.requiredNetwork?.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) == true) return
        scheduler.schedule(
            JobInfo
                .Builder(CHECK_JOB_ID, ComponentName(context, UpdateJob::class.java))
                .setPeriodic(DAY_MILLIS)
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED)
                .setRequiresBatteryNotLow(true)
                .setBackoffCriteria(30L * 60L * 1000L, JobInfo.BACKOFF_POLICY_EXPONENTIAL)
                .setPersisted(true)
                .build(),
        )
    }

    /** Has Android install the waiting update a little later, once the app is closed. */
    fun installSoon(context: Context) {
        val version = ready ?: return
        if (!enabled || preferences(context).getString(TRIED_VERSION, null) == version) return
        context.getSystemService(JobScheduler::class.java)?.schedule(
            JobInfo
                .Builder(INSTALL_JOB_ID, ComponentName(context, UpdateJob::class.java))
                .setMinimumLatency(60L * 1000L)
                .setBackoffCriteria(15L * 60L * 1000L, JobInfo.BACKOFF_POLICY_LINEAR)
                .setPersisted(true)
                .build(),
        )
    }

    /** Whether the app is doing something an update would cut off (installing one ends the app and its games). */
    private fun busy(context: Context): Boolean =
        Conversions.busy || Conversions.moving || Conversions.unpacking || Backups.status != null ||
            Backups.restoring || Backups.restoreDialogOpen || Backups.resetting || Installer.underWay > 0 ||
            OpenIphoneGame.shown || Backups.iphoneGameRunning(context)

    /** Checks the same release and refusal history for Refresh and the daily job. */
    private fun newerRelease(context: Context): Release? {
        val release = GitHub(context).latestRelease() ?: throw TryTomorrow("no usable release")
        if (!isNewer(release.version, installedVersion(context))) return null
        if (release.version == preferences(context).getString(REFUSED_VERSION, null)) {
            throw TryTomorrow("update previously rejected")
        }
        return release
    }

    /** A tap checks only the release listing, even when automatic updates are off. */
    internal fun checkNow(context: Context) {
        if (!working.compareAndSet(false, true)) {
            Toast.makeText(context, "An update check or install is already in progress.", Toast.LENGTH_SHORT).show()
            return
        }
        checking = true
        scope.launch {
            try {
                val release = withContext(Dispatchers.IO) { newerRelease(context) }
                offer = release
                if (release == null) {
                    Toast.makeText(context, "Game Bridge is up to date.", Toast.LENGTH_SHORT).show()
                } else {
                    ready =
                        release.version.takeIf {
                            preferences(context).getString(READY_VERSION, null) == it && apk(context, it).isFile
                        }
                }
            } catch (failure: Exception) {
                Log.w(TAG, "Manual update check failed", failure)
                Toast.makeText(context, "Couldn’t check for updates.", Toast.LENGTH_SHORT).show()
            } finally {
                checking = false
                working.set(false)
            }
        }
    }

    /** The player chose Download on a release found by Refresh. */
    internal fun downloadNow(context: Context) {
        val release = offer ?: return
        if (!working.compareAndSet(false, true)) {
            Toast.makeText(context, "An update is already in progress.", Toast.LENGTH_SHORT).show()
            return
        }
        downloading = true
        scope.launch {
            try {
                withContext(Dispatchers.IO) { download(context, release, AtomicBoolean(false)) }
                ready = release.version
                installSoon(context)
            } catch (failure: Exception) {
                Log.w(TAG, "Manual download failed", failure)
                Toast.makeText(context, "Couldn’t download the update.", Toast.LENGTH_SHORT).show()
            } finally {
                downloading = false
                working.set(false)
            }
        }
    }

    /**
     * Looks for a newer release and downloads it. Not for the main thread.
     *
     * `stopped` turns true when Android ends the job: a download stops, and goes on from there next time.
     * Returns false when it is worth trying again soon (no connection, or an install is under way).
     */
    internal fun check(
        context: Context,
        stopped: AtomicBoolean,
    ): Boolean {
        if (!enabled) return true
        if (!working.compareAndSet(false, true)) return false
        return try {
            val release = newerRelease(context) ?: return true
            if (release.version != ready || !apk(context, release.version).isFile) {
                download(context, release, stopped)
            }
            scope.launch {
                if (enabled) {
                    offer = null
                    ready = release.version
                    installSoon(context)
                }
            }
            true
        } catch (failure: Exception) {
            Log.w(TAG, "No update this time: $failure")
            // Anything but a bad connection would only fail the same way again: the next daily check is soon enough.
            failure !is IOException || failure is TryTomorrow
        } finally {
            working.set(false)
        }
    }

    /** Downloads a release and keeps it only when it is complete and a newer Game Bridge. */
    private fun download(
        context: Context,
        release: Release,
        stopped: AtomicBoolean,
    ) {
        ready = null
        // Saved before the files go, so a restart in between never looks for a file that is gone.
        preferences(context).edit().remove(READY_VERSION).commit()
        val folder = folder(context).apply { mkdirs() }
        val partial = File(folder, "${release.version}.part")
        folder
            .listFiles()
            .orEmpty()
            .filter { it != partial }
            .forEach(File::delete)
        // Room for the download, Android's own copy of it, and the unpacked app.
        if (folder.usableSpace < release.size * 4) throw TryTomorrow("not enough free space")
        GitHub(context).download(release, partial, stopped)
        if (sha256(partial) != release.sha256) {
            partial.delete()
            throw TryTomorrow("the download of ${release.version} came out damaged")
        }
        val info = context.packageManager.getPackageArchiveInfo(partial.path, 0)
        val installed = context.packageManager.getPackageInfo(context.packageName, 0)
        if (info?.packageName != context.packageName || info.longVersionCode <= installed.longVersionCode) {
            Log.w(TAG, "Release ${release.version} doesn't hold a newer Game Bridge")
            partial.delete()
            preferences(context).edit().putString(REFUSED_VERSION, release.version).apply()
            throw TryTomorrow("invalid update package")
        }
        val finished = apk(context, release.version)
        if (!partial.renameTo(finished)) throw IOException("couldn't keep the download")
        preferences(context).edit().putString(READY_VERSION, release.version).commit()
    }

    /**
     * Installs the waiting update while nobody uses the app. Not for the main thread.
     *
     * Returns false when the app is busy and Android should try again later. While the app is open it
     * does nothing: leaving the app schedules it again.
     */
    internal fun installUnattended(context: Context): Boolean {
        if (busy(context) || !working.compareAndSet(false, true)) return false
        try {
            val version = ready ?: return true
            val saved = preferences(context)
            if (!enabled || Confirmation.appVisible || saved.getString(TRIED_VERSION, null) == version) return true
            if (!context.packageManager.canRequestPackageInstalls()) return true
            var leftAlone = true
            val result =
                Installer(context).install(listOf(apk(context, version)), unattended = {
                    leftAlone = enabled && !Confirmation.appVisible && !busy(context)
                    // Written before Android ends this process, so a failing update can't be tried forever.
                    if (leftAlone) saved.edit().putString(TRIED_VERSION, version).commit()
                    leftAlone
                })
            // Only reached when it didn't install: a finished update ends this process.
            if (result is InstallResult.Failed) Log.w(TAG, "Update $version: ${result.reason}")
            return leftAlone || !enabled || Confirmation.appVisible
        } finally {
            working.set(false)
        }
    }

    /** Installs the waiting update because the user tapped Update, and tells them when it can't. */
    internal fun installNow(context: Context) {
        fun tell(text: String) = Toast.makeText(context, text, Toast.LENGTH_LONG).show()
        if (busy(context)) return tell("Wait until Game Bridge is done and iPhone games are closed, then update.")
        if (!working.compareAndSet(false, true)) return tell("Still checking for updates. Try again in a moment.")
        val version = ready
        if (version == null) {
            working.set(false)
            return
        }
        installing = true
        tell("Game Bridge closes to update. Open it again after.")
        scope.launch {
            try {
                val result = withContext(Dispatchers.IO) { Installer(context).install(listOf(apk(context, version))) }
                when (result) {
                    is InstallResult.Done -> Unit
                    is InstallResult.Failed -> tell(result.reason)
                    else -> tell("Android didn't accept the update.")
                }
            } finally {
                installing = false
                working.set(false)
            }
        }
    }

    /** Whether version `candidate` comes after `current`, number by number (0.10 comes after 0.9). */
    internal fun isNewer(
        candidate: String,
        current: String,
    ): Boolean {
        val new = candidate.split('.').map { it.toIntOrNull() ?: 0 }
        val old = current.split('.').map { it.toIntOrNull() ?: 0 }
        for (place in 0 until maxOf(new.size, old.size)) {
            val difference = (new.getOrNull(place) ?: 0) - (old.getOrNull(place) ?: 0)
            if (difference != 0) return difference > 0
        }
        return false
    }

    private fun sha256(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buffer = ByteArray(1 shl 16)
            while (true) {
                val count = input.read(buffer)
                if (count < 0) break
                digest.update(buffer, 0, count)
            }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }
}

/** A failure that trying again soon wouldn't change. */
private class TryTomorrow(
    reason: String,
) : IOException(reason)

/** A release's app file, as GitHub describes it. */
private class Release(
    val version: String,
    val address: String,
    val size: Long,
    val sha256: String,
)

/**
 * The project's releases on GitHub.
 *
 * Where they are comes from the asset `update-source.txt` (the project, then a key that may read it), which
 * `tools/build-app.sh` adds to the owner's private build; without it, the public project.
 */
private class GitHub(
    context: Context,
) {
    private val source =
        runCatching {
            context.assets
                .open("update-source.txt")
                .bufferedReader()
                .use { it.readLines() }
        }.getOrDefault(emptyList())
    private val project = source.getOrNull(0)?.trim() ?: "braxten509/arm32-bridge"
    private val key = source.getOrNull(1)?.trim().orEmpty()

    /** The newest full release, or null when there is none, or its app file isn't up yet. */
    fun latestRelease(): Release? {
        val connection = open("https://$API_HOST/repos/$project/releases/latest", "application/vnd.github+json")
        val text =
            try {
                if (connection.responseCode == HttpURLConnection.HTTP_NOT_FOUND) return null
                if (connection.responseCode != HttpURLConnection.HTTP_OK) {
                    throw refusal(connection.responseCode)
                }
                connection.inputStream.bufferedReader().use { it.readText() }
            } finally {
                connection.disconnect()
            }
        val release = JSONObject(text)
        val version = release.getString("tag_name").removePrefix("v")
        // It becomes a file name, so numbers and dots only.
        if (!Regex("[0-9]+(\\.[0-9]+)*").matches(version)) return null
        val files = release.getJSONArray("assets")
        val app =
            (0 until files.length())
                .map(files::getJSONObject)
                .firstOrNull { it.getString("name").endsWith(".apk") && it.optString("state") == "uploaded" }
                ?: return null
        val digest = app.optString("digest")
        if (!digest.startsWith("sha256:")) return null
        return Release(version, app.getString("url"), app.getLong("size"), digest.removePrefix("sha256:"))
    }

    /** Downloads the release's app file, going on where an earlier try stopped. */
    fun download(
        release: Release,
        target: File,
        stopped: AtomicBoolean,
    ) {
        if (target.length() > release.size) target.delete()
        val from = target.length()
        if (from == release.size) return
        val connection = open(release.address, "application/octet-stream", from)
        try {
            val goesOn = connection.responseCode == HttpURLConnection.HTTP_PARTIAL
            if (!goesOn && connection.responseCode != HttpURLConnection.HTTP_OK) throw refusal(connection.responseCode)
            if (goesOn && connection.getHeaderField("Content-Range")?.startsWith("bytes $from-") != true) {
                throw IOException("the download goes on from the wrong place")
            }
            var total = if (goesOn) from else 0L
            connection.inputStream.use { input ->
                FileOutputStream(target, goesOn).use { output ->
                    val buffer = ByteArray(1 shl 16)
                    while (true) {
                        if (stopped.get()) throw IOException("stopped; the rest comes next time")
                        val count = input.read(buffer)
                        if (count < 0) break
                        total += count
                        if (total > release.size) throw IOException("the download is bigger than it should be")
                        output.write(buffer, 0, count)
                    }
                }
            }
            if (total < release.size) throw IOException("the download ended early; the rest comes next time")
        } finally {
            connection.disconnect()
        }
    }

    /** GitHub said no: a busy server is worth another try soon, a refused key or a missing file isn't. */
    private fun refusal(code: Int): IOException {
        val reason = "GitHub answered $code"
        return if (code >= 500) IOException(reason) else TryTomorrow(reason)
    }

    /** Opens an address, following GitHub to where the file is kept. The key goes only to GitHub itself. */
    private fun open(
        address: String,
        accept: String,
        from: Long = 0,
    ): HttpURLConnection {
        var url = URL(address)
        repeat(MOST_REDIRECTS) {
            if (url.protocol != "https") throw IOException("not a safe address")
            val connection = url.openConnection() as HttpURLConnection
            connection.instanceFollowRedirects = false
            connection.connectTimeout = TIMEOUT_MILLIS
            connection.readTimeout = TIMEOUT_MILLIS
            connection.setRequestProperty("Accept", accept)
            connection.setRequestProperty("User-Agent", "GameBridge")
            if (key.isNotEmpty() && url.host == API_HOST) connection.setRequestProperty("Authorization", "Bearer $key")
            if (from > 0) connection.setRequestProperty("Range", "bytes=$from-")
            val next = connection.getHeaderField("Location")
            if (connection.responseCode !in 300..399 || next == null) return connection
            connection.disconnect()
            url = URL(url, next)
        }
        throw IOException("sent on too many times")
    }

    private companion object {
        const val API_HOST = "api.github.com"
        const val TIMEOUT_MILLIS = 20_000
        const val MOST_REDIRECTS = 5
    }
}

/** The bar above the games offers a download or installs a verified update. */
@Composable
internal fun MainActivity.UpdateBar(version: String) {
    val installing = Updates.installing
    val downloaded = Updates.ready == version
    val downloading = Updates.downloading
    Row(
        Modifier
            .fillMaxWidth()
            .padding(start = 12.dp, end = 12.dp, bottom = 12.dp)
            .clip(RoundedCornerShape(16.dp))
            .background(CardColor)
            .padding(start = 16.dp, top = 10.dp, end = 10.dp, bottom = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            if (downloaded) "Game Bridge $version is ready" else "Game Bridge $version is available",
            color = Color(0xFFE8E8EE),
            fontSize = 15.sp,
            modifier = Modifier.weight(1f).padding(end = 12.dp),
        )
        Button(
            onClick = {
                if (downloaded) Updates.installNow(applicationContext) else Updates.downloadNow(applicationContext)
            },
            enabled = !installing && !downloading && !Updates.checking,
            colors = ButtonDefaults.buttonColors(containerColor = Accent, contentColor = Color.White),
            contentPadding = PaddingValues(horizontal = 14.dp),
            modifier = Modifier.height(36.dp).widthIn(min = 96.dp),
        ) {
            val label =
                when {
                    installing -> "Updating"
                    downloading -> "Downloading"
                    downloaded -> "Update"
                    else -> "Download"
                }
            Text(label, fontSize = 13.sp)
        }
    }
}

/** The switch at the bottom of the games: each tap turns automatic updates on or off. */
@Composable
internal fun MainActivity.UpdatesLink() {
    Box(
        Modifier
            .clip(RoundedCornerShape(12.dp))
            .clickable { Updates.setEnabled(applicationContext, !Updates.enabled) }
            .padding(horizontal = 18.dp, vertical = 12.dp),
    ) {
        // The longer text holds the place, so nothing moves when it changes.
        Text(
            "Automatic updates: Off",
            color = Color.Transparent,
            fontSize = 14.sp,
            modifier = Modifier.clearAndSetSemantics {},
        )
        Text(
            if (Updates.enabled) "Automatic updates: On" else "Automatic updates: Off",
            color = AccentText,
            fontSize = 14.sp,
        )
    }
}
