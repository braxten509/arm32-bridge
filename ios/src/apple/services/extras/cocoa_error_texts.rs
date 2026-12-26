//! What an iPhone says about each of Foundation's own error numbers when the error names no file.
//!
//! Used by `super::error_texts`. Uses nothing else.
//!
//! Main parts, in order: `CocoaText`, the advice that several errors share, and `cocoa_text` with
//! its table.

/// The words Apple keeps for one error number.
pub(super) struct CocoaText {
    code: isize,
    /// The whole sentence for the player.
    pub(super) sentence: &'static str,
    pub(super) reason: Option<&'static str>,
    /// What the player can try.
    pub(super) advice: Option<&'static str>,
}

const ASK_FINDER: Option<&str> =
    Some("To view or change permissions, select the item in the Finder and choose File > Get Info.");
const TRY_AGAIN: Option<&str> =
    Some("Try your operation again. If that fails, quit and relaunch the application and try again.");
const GIVE_VALID: Option<&str> = Some("Please provide a valid value.");

/// The words for error number `code`, if Apple has any.
pub(super) fn cocoa_text(code: isize) -> Option<&'static CocoaText> {
    COCOA.iter().find(|text| text.code == code)
}

const fn text(
    code: isize,
    sentence: &'static str,
    reason: Option<&'static str>,
    advice: Option<&'static str>,
) -> CocoaText {
    CocoaText {
        code,
        sentence,
        reason,
        advice,
    }
}

const COCOA: [CocoaText; 42] = [
    text(4, "The file doesn’t exist.", Some("The file doesn’t exist."), None),
    text(255, "The file couldn’t be locked.", Some("The file couldn’t be locked."), Some("The file might already be locked, or you may not have permission to lock it.")),
    text(256, "The file couldn’t be opened.", None, None),
    text(257, "The file couldn’t be opened because you don’t have permission to view it.", Some("You don’t have permission."), ASK_FINDER),
    text(258, "The file name is invalid.", Some("The file name is invalid."), None),
    text(259, "The file couldn’t be opened because it isn’t in the correct format.", Some("The file isn’t in the correct format."), Some("The file might be corrupted, truncated, or in an unexpected format.")),
    text(260, "The file couldn’t be opened because it doesn’t exist.", Some("The file doesn’t exist."), None),
    text(261, "The file couldn’t be opened using the specified text encoding.", Some("The specified text encoding isn’t applicable."), Some("The file may have been saved using a different text encoding, or it may not be a text file.")),
    text(262, "The file couldn’t be opened because the specified URL type isn’t supported.", Some("The specified URL type isn’t supported."), None),
    text(263, "The item couldn’t be opened because it is too large.", Some("The item is too large."), None),
    text(264, "The file couldn’t be opened because the text encoding of the contents couldn’t be determined.", Some("The text encoding of the contents couldn’t be determined."), Some("You may be able to open the file by specifying a text encoding.")),
    text(512, "The file couldn’t be saved.", None, None),
    text(513, "The file couldn’t be saved because you don’t have permission.", Some("You don’t have permission."), ASK_FINDER),
    text(514, "The item couldn’t be saved because the file name is invalid.", Some("The file name is invalid."), None),
    text(516, "The file couldn’t be saved because a file with the same name already exists.", Some("A file with the same name already exists."), Some("To save the file, either provide a different name, or move aside or delete the existing file, and try again.")),
    text(517, "The file couldn’t be saved using the specified text encoding.", Some("The specified text encoding isn’t applicable."), Some("If possible, select a different text encoding.")),
    text(518, "The file couldn’t be saved because the specified URL type isn’t supported.", Some("The specified URL type isn’t supported."), None),
    text(640, "The file couldn’t be saved because there isn’t enough space.", Some("There isn’t enough space."), Some("Remove some files from the volume, and then try again.")),
    text(642, "The file couldn’t be saved because the volume is read only.", Some("The volume is read only."), Some("Try saving the file to another volume.")),
    text(1024, "The value is invalid.", Some("The value is invalid."), GIVE_VALID),
    text(2048, "The value is invalid.", Some("The value is invalid."), GIVE_VALID),
    text(3072, "The operation was cancelled.", Some("The operation was cancelled."), None),
    text(3328, "The requested operation couldn’t be completed because the feature is not supported.", Some("The requested operation is not supported."), None),
    text(3840, "The data couldn’t be read because it isn’t in the correct format.", Some("The data is not in the correct format."), None),
    text(3841, "The data couldn’t be read because it is in a format that this application doesn’t understand.", Some("The data is in a format that this application doesn’t understand."), None),
    text(3842, "The data couldn’t be read because of an error in the source of the data.", Some("An error occurred in the source of the data."), None),
    text(3851, "The data couldn’t be written because of an error in the destination for the data.", Some("An error occurred in the destination for the data."), None),
    text(3852, "The data couldn’t be written because of an error in the content of the data.", Some("An error occurred in the content of the data."), None),
    text(4097, "Couldn’t communicate with a helper application.", None, TRY_AGAIN),
    text(4099, "Couldn’t communicate with a helper application.", None, TRY_AGAIN),
    text(4101, "Couldn’t communicate with a helper application.", None, TRY_AGAIN),
    text(4353, "Couldn’t retrieve the contents of the file because it is not available on iCloud yet.", Some("The file is not available on iCloud yet."), Some("Please wait for the device which created this document to upload it to iCloud.")),
    text(4354, "Couldn’t upload the file to iCloud because there isn’t enough space in your account.", Some("There isn’t enough space in your account."), Some("Please visit iCloud Settings to make more space available on your account.")),
    text(4355, "Couldn’t access your iCloud account. The iCloud servers might be unreachable or your settings might be incorrect.", Some("The iCloud servers might be unreachable or your settings might be incorrect."), Some("Please check your network and your iCloud settings.")),
    text(4608, "Handoff couldn’t be completed.", None, None),
    text(4609, "Handoff couldn’t be completed because the network is not available.", None, Some("Please enable network connectivity and try again.")),
    text(4864, "The data couldn’t be read because it isn’t in the correct format.", Some("The data isn’t in the correct format."), None),
    text(4865, "The data couldn’t be read because it is missing.", Some("The data is missing."), None),
    text(4866, "The data couldn’t be written because it isn’t in the correct format.", Some("The data isn’t in the correct format."), None),
    text(4992, "The requested application data could not be downloaded because there is not enough storage on the device.", Some("There isn’t enough storage on the device."), Some("Remove some data or applications from your device and try again.")),
    text(4993, "The requested application data will exceed the size limit allowed for this application.", None, None),
    text(4994, "The requested application data doesn’t exist.", None, None),
];
