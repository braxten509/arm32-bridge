//! Android 8–14 runtime shim call-matching rules and `LegacyCompat` method specifications.
//!
//! Used by `dex_runtime_shims.rs` to match Android framework invoke instructions against the corresponding
//! `dev.braxten.gamebridge.LegacyCompat` static wrapper. Uses `dex_tables::MethodSpec`.
//!
//! Covers notification channels (API 26+), background `startService` (API 26+), translucent activity
//! orientation requests (API 27+), restricted `Build.getSerial()` (API 23–29+), `PendingIntent`
//! mutability flags (API 31+), exact alarm fallbacks (API 31+), and receiver export flags (API 34+).
//!
//! Main parts, in order: known base class lists, `LegacyCompat` `MethodSpec` constants, `RuntimeShimFlags`,
//! `match_call()`, and cross-dex subtype helpers.

use std::collections::HashMap;

use crate::dex_tables::MethodSpec;

pub const COMPAT_CLASS: &str = "Ldev/braxten/gamebridge/LegacyCompat;";
const PENDING_INTENT_CLASS: &str = "Landroid/app/PendingIntent;";
const NOTIFICATION_BUILDER_CLASS: &str = "Landroid/app/Notification$Builder;";
const NOTIFICATION_MANAGER_CLASS: &str = "Landroid/app/NotificationManager;";
const ALARM_MANAGER_CLASS: &str = "Landroid/app/AlarmManager;";
const BUILD_CLASS: &str = "Landroid/os/Build;";

const KNOWN_ACTIVITY_CLASSES: &[&str] = &[
    "Landroid/app/Activity;",
    "Landroid/app/NativeActivity;",
    "Landroid/app/ListActivity;",
    "Landroid/app/ActivityGroup;",
    "Landroid/app/TabActivity;",
    "Landroid/app/ExpandableListActivity;",
    "Landroid/support/v4/app/FragmentActivity;",
    "Landroid/support/v4/app/SupportActivity;",
    "Landroid/support/v7/app/AppCompatActivity;",
    "Landroid/support/v7/app/ActionBarActivity;",
    "Landroidx/fragment/app/FragmentActivity;",
    "Landroidx/appcompat/app/AppCompatActivity;",
    "Landroidx/activity/ComponentActivity;",
    "Landroidx/core/app/ComponentActivity;",
];

const KNOWN_CONTEXT_CLASSES: &[&str] = &[
    "Landroid/content/Context;",
    "Landroid/content/ContextWrapper;",
    "Landroid/view/ContextThemeWrapper;",
    "Landroid/app/Activity;",
    "Landroid/app/NativeActivity;",
    "Landroid/app/ListActivity;",
    "Landroid/app/ActivityGroup;",
    "Landroid/app/TabActivity;",
    "Landroid/app/ExpandableListActivity;",
    "Landroid/app/Application;",
    "Landroid/app/Service;",
    "Landroid/app/IntentService;",
    "Landroid/app/JobIntentService;",
    "Landroid/inputmethodservice/InputMethodService;",
    "Landroid/support/v4/app/FragmentActivity;",
    "Landroid/support/v4/app/SupportActivity;",
    "Landroid/support/v7/app/AppCompatActivity;",
    "Landroid/support/v7/app/ActionBarActivity;",
    "Landroidx/fragment/app/FragmentActivity;",
    "Landroidx/appcompat/app/AppCompatActivity;",
    "Landroidx/activity/ComponentActivity;",
    "Landroidx/core/app/ComponentActivity;",
];

const PENDING_GET_ACTIVITY_4: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getActivity",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &["Landroid/content/Context;", "I", "Landroid/content/Intent;", "I"],
};

const PENDING_GET_ACTIVITY_5: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getActivity",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &[
        "Landroid/content/Context;",
        "I",
        "Landroid/content/Intent;",
        "I",
        "Landroid/os/Bundle;",
    ],
};

const PENDING_GET_ACTIVITIES_4: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getActivities",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &["Landroid/content/Context;", "I", "[Landroid/content/Intent;", "I"],
};

const PENDING_GET_ACTIVITIES_5: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getActivities",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &[
        "Landroid/content/Context;",
        "I",
        "[Landroid/content/Intent;",
        "I",
        "Landroid/os/Bundle;",
    ],
};

const PENDING_GET_BROADCAST: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getBroadcast",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &["Landroid/content/Context;", "I", "Landroid/content/Intent;", "I"],
};

const PENDING_GET_SERVICE: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getService",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &["Landroid/content/Context;", "I", "Landroid/content/Intent;", "I"],
};

const PENDING_GET_FOREGROUND_SERVICE: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getForegroundService",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &["Landroid/content/Context;", "I", "Landroid/content/Intent;", "I"],
};

const REGISTER_RECEIVER_2: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "registerReceiver",
    return_type: "Landroid/content/Intent;",
    parameter_types: &[
        "Landroid/content/Context;",
        "Landroid/content/BroadcastReceiver;",
        "Landroid/content/IntentFilter;",
    ],
};

const REGISTER_RECEIVER_3: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "registerReceiver",
    return_type: "Landroid/content/Intent;",
    parameter_types: &[
        "Landroid/content/Context;",
        "Landroid/content/BroadcastReceiver;",
        "Landroid/content/IntentFilter;",
        "I",
    ],
};

const REGISTER_RECEIVER_4: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "registerReceiver",
    return_type: "Landroid/content/Intent;",
    parameter_types: &[
        "Landroid/content/Context;",
        "Landroid/content/BroadcastReceiver;",
        "Landroid/content/IntentFilter;",
        "Ljava/lang/String;",
        "Landroid/os/Handler;",
    ],
};

const REGISTER_RECEIVER_5: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "registerReceiver",
    return_type: "Landroid/content/Intent;",
    parameter_types: &[
        "Landroid/content/Context;",
        "Landroid/content/BroadcastReceiver;",
        "Landroid/content/IntentFilter;",
        "Ljava/lang/String;",
        "Landroid/os/Handler;",
        "I",
    ],
};

const BUILD_NOTIFICATION: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "buildNotification",
    return_type: "Landroid/app/Notification;",
    parameter_types: &[NOTIFICATION_BUILDER_CLASS],
};

const GET_NOTIFICATION: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getNotification",
    return_type: "Landroid/app/Notification;",
    parameter_types: &[NOTIFICATION_BUILDER_CLASS],
};

const NOTIFY_2: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "notify",
    return_type: "V",
    parameter_types: &[NOTIFICATION_MANAGER_CLASS, "I", "Landroid/app/Notification;"],
};

const NOTIFY_3: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "notify",
    return_type: "V",
    parameter_types: &[
        NOTIFICATION_MANAGER_CLASS,
        "Ljava/lang/String;",
        "I",
        "Landroid/app/Notification;",
    ],
};

const START_SERVICE: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "startService",
    return_type: "Landroid/content/ComponentName;",
    parameter_types: &["Landroid/content/Context;", "Landroid/content/Intent;"],
};

const SET_REQUESTED_ORIENTATION: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "setRequestedOrientation",
    return_type: "V",
    parameter_types: &["Landroid/app/Activity;", "I"],
};

const BUILD_GET_SERIAL: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getSerial",
    return_type: "Ljava/lang/String;",
    parameter_types: &[],
};

const ALARM_SET_EXACT: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "setExact",
    return_type: "V",
    parameter_types: &[ALARM_MANAGER_CLASS, "I", "J", PENDING_INTENT_CLASS],
};

const ALARM_SET_EXACT_LISTENER: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "setExact",
    return_type: "V",
    parameter_types: &[
        ALARM_MANAGER_CLASS,
        "I",
        "J",
        "Ljava/lang/String;",
        "Landroid/app/AlarmManager$OnAlarmListener;",
        "Landroid/os/Handler;",
    ],
};

const ALARM_SET_EXACT_AND_ALLOW_WHILE_IDLE: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "setExactAndAllowWhileIdle",
    return_type: "V",
    parameter_types: &[ALARM_MANAGER_CLASS, "I", "J", PENDING_INTENT_CLASS],
};

/// Which Android runtime shims are active for a target-SDK transition.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct RuntimeShimFlags {
    pub notification_channels: bool,
    pub background_services: bool,
    pub translucent_orientation: bool,
    pub restricted_serial: bool,
    pub pending_intent_flags: bool,
    pub exact_alarms: bool,
    pub receiver_export_flags: bool,
}

impl RuntimeShimFlags {
    /// Returns the shims needed when raising `targetSdkVersion` from `old_target` to `new_target`.
    pub fn from_sdk_transition(old_target: u32, new_target: u32) -> Self {
        Self {
            notification_channels: old_target < 26 && new_target >= 26,
            background_services: old_target < 26 && new_target >= 26,
            translucent_orientation: old_target < 27 && new_target >= 27,
            restricted_serial: (old_target < 23 && new_target >= 23) || (old_target < 29 && new_target >= 29),
            pending_intent_flags: old_target < 31 && new_target >= 31,
            exact_alarms: old_target < 31 && new_target >= 31,
            receiver_export_flags: old_target < 34 && new_target >= 34,
        }
    }

    /// True when at least one runtime shim is enabled.
    pub fn any(self) -> bool {
        self.notification_channels
            || self.background_services
            || self.translucent_orientation
            || self.restricted_serial
            || self.pending_intent_flags
            || self.exact_alarms
            || self.receiver_export_flags
    }
}

/// Matches an invoke instruction against active runtime shims, returning `(spec, new_opcode, reason)`.
pub fn match_call(
    opcode: u8,
    class_name: &str,
    method_name: &str,
    signature: &str,
    superclasses: &HashMap<String, String>,
    flags: RuntimeShimFlags,
) -> Option<(MethodSpec, u8, &'static str)> {
    let static_opcode = match opcode {
        0x6E | 0x71 => 0x71,
        0x74 | 0x77 => 0x77,
        _ => return None,
    };
    if matches!(opcode, 0x71 | 0x77) {
        return match_static_call(static_opcode, class_name, method_name, signature, flags);
    }
    if flags.background_services
        && method_name == "startService"
        && signature == "(Landroid/content/Intent;)Landroid/content/ComponentName;"
        && is_known_subtype(class_name, KNOWN_CONTEXT_CLASSES, superclasses)
    {
        return Some((
            START_SERVICE,
            static_opcode,
            "Context.startService background compatibility shim (Android 8+)",
        ));
    }
    if flags.translucent_orientation
        && method_name == "setRequestedOrientation"
        && signature == "(I)V"
        && is_known_subtype(class_name, KNOWN_ACTIVITY_CLASSES, superclasses)
    {
        return Some((
            SET_REQUESTED_ORIENTATION,
            static_opcode,
            "Activity.setRequestedOrientation compatibility shim (Android 8+)",
        ));
    }
    if flags.exact_alarms && is_subtype_of(class_name, ALARM_MANAGER_CLASS, superclasses) {
        let spec = match (method_name, signature) {
            ("setExact", "(IJLandroid/app/PendingIntent;)V") => ALARM_SET_EXACT,
            ("setExact", "(IJLjava/lang/String;Landroid/app/AlarmManager$OnAlarmListener;Landroid/os/Handler;)V") => {
                ALARM_SET_EXACT_LISTENER
            }
            ("setExactAndAllowWhileIdle", "(IJLandroid/app/PendingIntent;)V") => ALARM_SET_EXACT_AND_ALLOW_WHILE_IDLE,
            _ => return None,
        };
        return Some((
            spec,
            static_opcode,
            "AlarmManager exact alarm fallback shim (Android 12+)",
        ));
    }
    if flags.receiver_export_flags
        && method_name == "registerReceiver"
        && is_known_subtype(class_name, KNOWN_CONTEXT_CLASSES, superclasses)
    {
        let spec = match signature {
            "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;)Landroid/content/Intent;" => {
                REGISTER_RECEIVER_2
            }
            "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;I)Landroid/content/Intent;" => {
                REGISTER_RECEIVER_3
            }
            "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;Ljava/lang/String;Landroid/os/Handler;)Landroid/content/Intent;" => {
                REGISTER_RECEIVER_4
            }
            "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;Ljava/lang/String;Landroid/os/Handler;I)Landroid/content/Intent;" => {
                REGISTER_RECEIVER_5
            }
            _ => return None,
        };
        return Some((
            spec,
            static_opcode,
            "Context.registerReceiver export flag shim (Android 14+)",
        ));
    }
    if flags.notification_channels {
        if signature == "()Landroid/app/Notification;"
            && is_subtype_of(class_name, NOTIFICATION_BUILDER_CLASS, superclasses)
        {
            let spec = match method_name {
                "build" => BUILD_NOTIFICATION,
                "getNotification" => GET_NOTIFICATION,
                _ => return None,
            };
            return Some((
                spec,
                static_opcode,
                "Notification channel compatibility shim (Android 8+)",
            ));
        }
        if method_name == "notify" && is_subtype_of(class_name, NOTIFICATION_MANAGER_CLASS, superclasses) {
            let spec = match signature {
                "(ILandroid/app/Notification;)V" => NOTIFY_2,
                "(Ljava/lang/String;ILandroid/app/Notification;)V" => NOTIFY_3,
                _ => return None,
            };
            return Some((
                spec,
                static_opcode,
                "Notification channel compatibility shim (Android 8+)",
            ));
        }
    }
    None
}

fn match_static_call(
    static_opcode: u8,
    class_name: &str,
    method_name: &str,
    signature: &str,
    flags: RuntimeShimFlags,
) -> Option<(MethodSpec, u8, &'static str)> {
    if flags.pending_intent_flags && class_name == PENDING_INTENT_CLASS {
        let spec = match (method_name, signature) {
            ("getActivity", "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;") => {
                PENDING_GET_ACTIVITY_4
            }
            (
                "getActivity",
                "(Landroid/content/Context;ILandroid/content/Intent;ILandroid/os/Bundle;)Landroid/app/PendingIntent;",
            ) => PENDING_GET_ACTIVITY_5,
            ("getActivities", "(Landroid/content/Context;I[Landroid/content/Intent;I)Landroid/app/PendingIntent;") => {
                PENDING_GET_ACTIVITIES_4
            }
            (
                "getActivities",
                "(Landroid/content/Context;I[Landroid/content/Intent;ILandroid/os/Bundle;)Landroid/app/PendingIntent;",
            ) => PENDING_GET_ACTIVITIES_5,
            ("getBroadcast", "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;") => {
                PENDING_GET_BROADCAST
            }
            ("getService", "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;") => {
                PENDING_GET_SERVICE
            }
            (
                "getForegroundService",
                "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;",
            ) => PENDING_GET_FOREGROUND_SERVICE,
            _ => return None,
        };
        return Some((spec, static_opcode, "PendingIntent mutability flag shim (Android 12+)"));
    }
    if flags.restricted_serial
        && class_name == BUILD_CLASS
        && method_name == "getSerial"
        && signature == "()Ljava/lang/String;"
    {
        return Some((
            BUILD_GET_SERIAL,
            static_opcode,
            "Build.getSerial compatibility shim (Android 9+)",
        ));
    }
    None
}

fn is_known_subtype(class_name: &str, roots: &[&str], superclasses: &HashMap<String, String>) -> bool {
    let mut current = class_name;
    for _ in 0..32 {
        if roots.contains(&current) {
            return true;
        }
        let Some(parent) = superclasses.get(current) else {
            return false;
        };
        current = parent.as_str();
    }
    false
}

fn is_subtype_of(class_name: &str, ancestor: &str, superclasses: &HashMap<String, String>) -> bool {
    let mut current = class_name;
    for _ in 0..32 {
        if current == ancestor {
            return true;
        }
        let Some(parent) = superclasses.get(current) else {
            return false;
        };
        current = parent.as_str();
    }
    false
}
