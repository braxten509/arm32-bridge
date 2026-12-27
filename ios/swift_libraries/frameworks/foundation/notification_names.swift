// The names apps ask for the messages of Foundation's own classes with; they are compiled into the app.
//
// Used by: apps that observe with `NotificationCenter.addObserver(of:for:)`, as in `for: .cookiesChanged`.
// Uses: the message types in `notification_messages.swift`.
// Main parts, in order: one name for each message.

import ObjectiveC

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<HTTPCookieStorage.CookiesChangedMessage> {
    @_alwaysEmitIntoClient
    public static var cookiesChanged:
        NotificationCenter.BaseMessageIdentifier<HTTPCookieStorage.CookiesChangedMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<UndoManager.WillUndoChangeMessage> {
    @_alwaysEmitIntoClient
    public static var willUndoChange: NotificationCenter.BaseMessageIdentifier<UndoManager.WillUndoChangeMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<UndoManager.WillRedoChangeMessage> {
    @_alwaysEmitIntoClient
    public static var willRedoChange: NotificationCenter.BaseMessageIdentifier<UndoManager.WillRedoChangeMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<UndoManager.CheckpointMessage> {
    @_alwaysEmitIntoClient
    public static var checkpoint: NotificationCenter.BaseMessageIdentifier<UndoManager.CheckpointMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<UndoManager.DidOpenUndoGroupMessage> {
    @_alwaysEmitIntoClient
    public static var didOpenUndoGroup: NotificationCenter.BaseMessageIdentifier<UndoManager.DidOpenUndoGroupMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<UndoManager.WillCloseUndoGroupMessage> {
    @_alwaysEmitIntoClient
    public static var willCloseUndoGroup:
        NotificationCenter.BaseMessageIdentifier<UndoManager.WillCloseUndoGroupMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<NSMetadataQuery.DidFinishGatheringMessage> {
    @_alwaysEmitIntoClient
    public static var didFinishGathering:
        NotificationCenter.BaseMessageIdentifier<NSMetadataQuery.DidFinishGatheringMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<NSMetadataQuery.DidStartGatheringMessage> {
    @_alwaysEmitIntoClient
    public static var didStartGathering:
        NotificationCenter.BaseMessageIdentifier<NSMetadataQuery.DidStartGatheringMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<Calendar.CalendarDayChangedMessage> {
    @_alwaysEmitIntoClient
    public static var calendarDayChanged: NotificationCenter.BaseMessageIdentifier<Calendar.CalendarDayChangedMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<Date.SystemClockDidChangeMessage> {
    @_alwaysEmitIntoClient
    public static var systemClockDidChange: NotificationCenter.BaseMessageIdentifier<Date.SystemClockDidChangeMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<ProcessInfo.PowerStateDidChangeMessage> {
    @_alwaysEmitIntoClient
    public static var powerStateDidChange:
        NotificationCenter.BaseMessageIdentifier<ProcessInfo.PowerStateDidChangeMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<ProcessInfo.ThermalStateDidChangeMessage> {
    @_alwaysEmitIntoClient
    public static var thermalStateDidChange:
        NotificationCenter.BaseMessageIdentifier<ProcessInfo.ThermalStateDidChangeMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<FileHandle.DataAvailableMessage> {
    @_alwaysEmitIntoClient
    public static var dataAvailable: NotificationCenter.BaseMessageIdentifier<FileHandle.DataAvailableMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<Bundle.DidLoadMessage> {
    @_alwaysEmitIntoClient
    public static var didLoad: NotificationCenter.BaseMessageIdentifier<Bundle.DidLoadMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<UserDefaults.DidChangeMessage> {
    @_alwaysEmitIntoClient
    public static var didChange: NotificationCenter.BaseMessageIdentifier<UserDefaults.DidChangeMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<UserDefaults.SizeLimitExceededMessage> {
    @_alwaysEmitIntoClient
    public static var sizeLimitExceeded:
        NotificationCenter.BaseMessageIdentifier<UserDefaults.SizeLimitExceededMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<Port.DidBecomeInvalidMessage> {
    @_alwaysEmitIntoClient
    public static var didBecomeInvalid: NotificationCenter.BaseMessageIdentifier<Port.DidBecomeInvalidMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<Locale.CurrentLocaleDidChangeMessage> {
    @_alwaysEmitIntoClient
    public static var currentLocaleDidChange:
        NotificationCenter.BaseMessageIdentifier<Locale.CurrentLocaleDidChangeMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<FileManager.UbiquityIdentityDidChangeMessage> {
    @_alwaysEmitIntoClient
    public static var ubiquityIdentityDidChange:
        NotificationCenter.BaseMessageIdentifier<FileManager.UbiquityIdentityDidChangeMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<NSBundleResourceRequest.LowDiskSpaceMessage> {
    @_alwaysEmitIntoClient
    public static var lowDiskSpace:
        NotificationCenter.BaseMessageIdentifier<NSBundleResourceRequest.LowDiskSpaceMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<NSExtensionContext.DidBecomeActiveMessage> {
    @_alwaysEmitIntoClient
    public static var didBecomeActive:
        NotificationCenter.BaseMessageIdentifier<NSExtensionContext.DidBecomeActiveMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<NSExtensionContext.DidEnterBackgroundMessage> {
    @_alwaysEmitIntoClient
    public static var didEnterBackground:
        NotificationCenter.BaseMessageIdentifier<NSExtensionContext.DidEnterBackgroundMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<NSExtensionContext.WillEnterForegroundMessage> {
    @_alwaysEmitIntoClient
    public static var willEnterForeground:
        NotificationCenter.BaseMessageIdentifier<NSExtensionContext.WillEnterForegroundMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<NSExtensionContext.WillResignActiveMessage> {
    @_alwaysEmitIntoClient
    public static var willResignActive:
        NotificationCenter.BaseMessageIdentifier<NSExtensionContext.WillResignActiveMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<UndoManager.DidUndoChangeMessage> {
    @_alwaysEmitIntoClient
    public static var didUndoChange: NotificationCenter.BaseMessageIdentifier<UndoManager.DidUndoChangeMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<UndoManager.DidRedoChangeMessage> {
    @_alwaysEmitIntoClient
    public static var didRedoChange: NotificationCenter.BaseMessageIdentifier<UndoManager.DidRedoChangeMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<UndoManager.DidCloseUndoGroupMessage> {
    @_alwaysEmitIntoClient
    public static var didCloseUndoGroup:
        NotificationCenter.BaseMessageIdentifier<UndoManager.DidCloseUndoGroupMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<TimeZone.SystemTimeZoneDidChangeMessage> {
    @_alwaysEmitIntoClient
    public static var systemTimeZoneDidChange:
        NotificationCenter.BaseMessageIdentifier<TimeZone.SystemTimeZoneDidChangeMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<FileHandle.ConnectionAcceptedMessage> {
    @_alwaysEmitIntoClient
    public static var connectionAccepted:
        NotificationCenter.BaseMessageIdentifier<FileHandle.ConnectionAcceptedMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<FileHandle.ReadToEndOfFileCompletionMessage> {
    @_alwaysEmitIntoClient
    public static var readToEndOfFileCompletion:
        NotificationCenter.BaseMessageIdentifier<FileHandle.ReadToEndOfFileCompletionMessage> {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
    where Self == NotificationCenter.BaseMessageIdentifier<FileHandle.ReadCompletionMessage> {
    @_alwaysEmitIntoClient
    public static var readCompletion: NotificationCenter.BaseMessageIdentifier<FileHandle.ReadCompletionMessage> {
        .init()
    }
}
