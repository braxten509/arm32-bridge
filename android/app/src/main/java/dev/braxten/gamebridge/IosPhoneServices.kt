// The one door between an iPhone game and the phone's services: notifications, links, sharing and later ones.
//
// Used by IosGameActivity.kt, which passes on the game's commands and the screen's life. The game's side is
// ios/src/apple/services/phone_services, joined by ios/src/loader/android_services.rs. Uses one file for each
// service (IosNotifications.kt, IosLinks.kt, IosSharing.kt, IosMicrophone.kt, IosPhotos.kt,
// IosScreenRecording.kt, IosVoice.kt, IosHearing.kt, IosOwnMusic.kt) and IosGameAnswers.kt.
//
// This is where a service that needs an Android permission is closed to a game whose player didn't say yes.
//
// To add a service, write a class that is a PhoneService and add it to the list in IosPhoneServices.start.
// Main parts: IosServiceNatives, PhoneService, PhoneScreen (what a service gets), and IosPhoneServices.

package dev.braxten.gamebridge

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.IntentSender
import android.content.pm.PackageManager
import java.io.File

/** Stands between the words of a command or of news. */
internal const val BETWEEN_WORDS = "\u001f"

/** The game's side of the phone's services (ios/src/loader/android_services.rs). */
internal object IosServiceNatives {
    /** Tells before the game starts which services there are, their names joined with [BETWEEN_WORDS]. */
    external fun available(names: String)

    /** News of request `request`, or (0) by itself. The event "cancelled" means a request gets no answer. */
    external fun news(
        service: String,
        request: Long,
        event: String,
        words: String,
        bytes: ByteArray?,
    )
}

/** One of the phone's services for a game. */
internal interface PhoneService {
    val name: String

    /** The Android permissions it needs, asked only when the game asks to use it. */
    val permissions: List<String> get() = emptyList()

    /** The commands that need no answer of the player, of a service that has permissions. */
    val open: Set<String> get() = emptySet()

    /** Whether Android lets Game Bridge use it now. */
    fun allowed(screen: PhoneScreen): Boolean =
        permissions.all { screen.activity.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }

    /** Just before the game starts. */
    fun start() {}

    /** A command of the game, on the screen's thread. A `request` other than 0 is owed one piece of news. */
    fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {}

    /** A question the game waits for, on the game's own thread. */
    fun now(
        command: String,
        words: List<String>,
    ): String? = null

    fun pause() {}

    fun resume() {}

    /** Detaches activity-bound UI before Android rebuilds the activity while the game keeps running. */
    fun detachForRebuild() {}

    /** Reattaches to the newly rebuilt activity (`screen.activity` is already updated). */
    fun rebind() {}

    /** The screen goes away for good. */
    fun stop() {}

    /** An activity started for `request` came back. */
    fun activityResult(
        request: Long,
        result: Int,
        data: Intent?,
    ) {}

    /** The screen was opened or brought to the front with this request. */
    fun opened(intent: Intent) {}
}

/** What a service gets of the game's screen. */
internal class PhoneScreen(
    activity: Activity,
    val gameId: String,
    val app: File,
    val home: File,
) {
    /** Latest live activity hosting the game screen; updated when Android rebuilds the activity. */
    @Volatile
    var activity: Activity = activity
        private set

    /** Process-scoped application context safe to keep across activity rebuilds. */
    val appContext: Context = activity.applicationContext

    /** What this game's player said about each service. */
    val answers = IosGameAnswers(appContext, gameId)

    /** The requests still owed an answer, by service. */
    private val owed = mutableSetOf<Pair<String, Long>>()

    /** Activities that are to come back, by the number Android was given. */
    private val started = IphoneScreen.PendingRequests<Pair<String, Long>>(FIRST_RESULT, MOST_CODES)

    fun updateActivity(next: Activity) {
        activity = next
    }

    /** Tells the game news; with a `request`, only if it is still owed. */
    @Synchronized
    fun news(
        service: String,
        request: Long,
        event: String,
        words: List<String> = emptyList(),
        bytes: ByteArray? = null,
    ) {
        if (request != 0L && !owed.remove(service to request)) return
        IosServiceNatives.news(service, request, event, words.joinToString(BETWEEN_WORDS), bytes)
    }

    @Synchronized
    fun owe(
        service: String,
        request: Long,
    ) {
        if (request != 0L) owed.add(service to request)
    }

    /** Whether the game still waits for this request's answer. */
    @Synchronized
    fun owes(
        service: String,
        request: Long,
    ) = (service to request) in owed

    /** Closes what `startForResult` opened for this request. */
    fun closeForResult(
        service: String,
        request: Long,
    ) = started.entries().filter { it.second == service to request }.forEach { activity.finishActivity(it.first) }

    /** Opens `intent` for an answer, which the service gets in `activityResult`; false when nothing can. */
    fun startForResult(
        service: String,
        request: Long,
        intent: Intent,
    ): Boolean {
        val (code, _) = started.allocate(service to request)
        val ok = startIosActivityForResult(activity, intent, code)
        if (!ok) started.remove(code)
        return ok
    }

    /** The same for a question Android puts up by itself, as for deleting pictures. */
    fun startSenderForResult(
        service: String,
        request: Long,
        sender: IntentSender,
    ): Boolean {
        val (code, _) = started.allocate(service to request)
        val ok = startIosIntentSenderForResult(activity, sender, code)
        if (!ok) started.remove(code)
        return ok
    }

    fun whose(code: Int) = started.take(code)

    /** Every request still owed is answered as cancelled. */
    @Synchronized
    fun cancelAll() {
        for ((service, request) in owed.toList()) news(service, request, "cancelled")
        started.drainAll()
    }

    private companion object {
        const val FIRST_RESULT = 0x5500
        const val MOST_CODES = 0x100
    }
}

/** The services of the game's screen. */
internal class IosPhoneServices(
    private var activity: Activity,
) {
    private var screen: PhoneScreen? = null
    private var services = emptyMap<String, PhoneService>()

    /** Permission questions Android has up, by the number it was given. */
    private val questions = IphoneScreen.PendingRequests<Pair<PhoneService, Long>>(FIRST_QUESTION, MOST_QUESTIONS)

    /** Taps and links that came before the services were there, for them to hear once. */
    private val early = mutableListOf<Intent>()

    /** Tells the game, just before it starts, what this phone has. */
    fun start(
        gameId: String,
        app: File,
        home: File,
        isResumed: Boolean,
    ) {
        val screen = PhoneScreen(activity, gameId, app, home)
        this.screen = screen
        val list =
            listOfNotNull<PhoneService>(
                IosNotifications(screen),
                IosLinks(screen),
                IosSharing(screen),
                IosMicrophone().takeIf { activity.packageManager.hasSystemFeature(PackageManager.FEATURE_MICROPHONE) },
                IosPhotos(screen),
                IosPhotosAdd(),
                IosScreenRecording(screen),
                IosLocation(screen),
                IosPreciseLocation(screen),
                IosAuthentication(screen),
                IosContacts(screen),
                IosContactSaving(),
                IosCalendar(screen),
                IosCalendarAdding(),
                IosReminders(),
                IosBluetooth(screen),
                IosMotion(screen),
                IosNearby(screen),
                IosExtensions(screen),
                IosWidgetRequests(screen),
                IosLiveActivities(screen),
                IosVoice(screen),
                IosHearing(screen).takeIf { IosHearing.isThere(activity) },
                IosOwnMusic(screen),
            )
        services = list.associateBy { it.name }
        list.forEach { it.start() }
        IosServiceNatives.available(list.joinToString(BETWEEN_WORDS) { it.name })
        if (isResumed) resume()
        opened(activity.intent)
        early.forEach(::opened)
        early.clear()
    }

    /** A command of the game, on the screen's thread. */
    fun command(
        name: String,
        command: String,
        words: String,
        bytes: ByteArray?,
        request: Long,
    ) {
        val screen = screen
        val service = services[name]
        if (screen == null || service == null) {
            if (request != 0L) IosServiceNatives.news(name, request, "cancelled", "", null)
            return
        }
        screen.owe(name, request)
        val given = words.split(BETWEEN_WORDS)
        if (command == "permission") {
            ask(screen, service, request)
        } else if (may(screen, service, command)) {
            service.command(request, command, given, bytes)
        } else if (request != 0L) {
            screen.news(name, request, "cancelled")
        }
    }

    /** A question the game waits for, on its own thread. */
    fun now(
        name: String,
        command: String,
        words: String,
    ): String? {
        val screen = screen ?: return null
        val service = services[name] ?: return null
        val given = words.split(BETWEEN_WORDS)
        return when {
            command == "allowed" -> {
                if (service.allowed(screen)) "1" else "0"
            }

            command == "answer" -> {
                screen.answers.of(name)
            }

            command == "keep" -> {
                given.firstOrNull()?.takeIf { it in ANSWERS }?.let { screen.answers.keep(name, it) }
                ""
            }

            may(screen, service, command) -> {
                service.now(command, given)
            }

            else -> {
                null
            }
        }
    }

    /** Whether this game may give this command. */
    private fun may(
        screen: PhoneScreen,
        service: PhoneService,
        command: String,
    ): Boolean {
        if (service.permissions.isEmpty() || command in service.open) return true
        val said = screen.answers::allowed
        return when {
            // Saving contacts is asked apart from reading them.
            service.name == "contacts" && command == "save" -> said("contacts") && said("contacts_save")

            // A game that may only add to the calendar may still save; the calendar service holds it to that.
            service.name == "calendar" && command == "save" -> said("calendar") || said("calendar_write")

            // A game that may only add pictures may still save them.
            service.name == "photos" && command == "save" -> said("photos") || said("photosadd")

            else -> said(service.name)
        }
    }

    private fun ask(
        screen: PhoneScreen,
        service: PhoneService,
        request: Long,
    ) {
        if (service.allowed(screen) || service.permissions.isEmpty()) {
            screen.news(service.name, request, if (service.allowed(screen)) "allowed" else "never")
            return
        }
        val (code, evicted) = questions.allocate(service to request)
        evicted?.let { (oldService, oldRequest) -> screen.news(oldService.name, oldRequest, "cancelled") }
        activity.requestPermissions(service.permissions.toTypedArray(), code)
    }

    /** Takes Android's answer to a permission question if it is one of these. */
    fun answered(
        code: Int,
        permissions: Array<out String>,
        results: IntArray,
    ): Boolean {
        val (service, request) = questions.take(code) ?: return false
        val screen = screen ?: return true
        val refusedForGood =
            permissions.indices.any {
                results.getOrNull(it) != PackageManager.PERMISSION_GRANTED &&
                    !activity.shouldShowRequestPermissionRationale(permissions[it])
            }
        val event =
            when {
                results.isEmpty() -> "cancelled"

                service.allowed(screen) -> "allowed"

                // Granted, yet switched off in Android's settings; or Android no longer asks.
                results.all { it == PackageManager.PERMISSION_GRANTED } || refusedForGood -> "never"

                else -> "refused"
            }
        screen.news(service.name, request, event)
        return true
    }

    /** Takes the activity result if a service started that activity. */
    fun result(
        code: Int,
        result: Int,
        data: Intent?,
    ): Boolean {
        val (name, request) = screen?.whose(code) ?: return false
        services[name]?.activityResult(request, result, data)
        return true
    }

    fun opened(intent: Intent) {
        // Brought back from the recent apps with the request it was first opened with: already heard.
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        if (screen == null) {
            early.add(intent)
        } else {
            services.values.forEach { it.opened(intent) }
        }
    }

    fun pause() = services.values.forEach { it.pause() }

    fun resume() = services.values.forEach { it.resume() }

    /** Detaches activity-bound dialogs and overlays without cancelling pending requests. */
    fun detachForRebuild() = services.values.forEach { it.detachForRebuild() }

    /** Reattaches all running services to a rebuilt activity instance. */
    fun rebind(
        next: Activity,
        isResumed: Boolean,
    ) {
        activity = next
        screen?.updateActivity(next)
        services.values.forEach { it.rebind() }
        if (isResumed) resume()
    }

    fun close() {
        services.values.forEach { it.stop() }
        screen?.cancelAll()
        screen = null
        services = emptyMap()
        questions.drainAll()
        early.clear()
    }

    private companion object {
        const val FIRST_QUESTION = 0x5400
        const val MOST_QUESTIONS = 0x100
        val ANSWERS = setOf(SAID_YES, "no", "never")
    }
}
