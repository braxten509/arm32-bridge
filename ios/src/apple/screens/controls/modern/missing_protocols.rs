//! UIKit delegate protocol registrations and large-content edge-inset storage.
//!
//! Used by `super::register`. Registers UIKit Objective-C delegate protocols with their method
//! lists, delegates companion framework protocols to `super::framework_protocols`, and provides
//! stored `UIEdgeInsets` accessors for `UIView` and `UIBarItem`.
//!
//! Uses `crate::apple::screens::controls::Insets`, `crate::apple::shared::{object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `UIKIT_PROTOCOLS` table, `register`, and stored edge-inset helpers.

use crate::apple::screens::controls::Insets;
use crate::apple::shared::object::{methods, register_protocol};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const UIKIT_PROTOCOLS: &[(&str, &[(&str, &str)])] = &[
    (
        "UIApplicationDelegate",
        &[
            ("application:didFinishLaunchingWithOptions:", "B@:@@"),
            ("application:configurationForConnectingSceneSession:options:", "@@:@@@"),
            ("application:didDiscardSceneSessions:", "v@:@@"),
            ("application:continueUserActivity:restorationHandler:", "B@:@@@?"),
            ("application:didFailToContinueUserActivityWithType:error:", "v@:@@@"),
            ("application:didUpdateUserActivity:", "v@:@@"),
            ("application:didReceiveRemoteNotification:fetchCompletionHandler:", "v@:@@@?"),
            ("application:handleEventsForBackgroundURLSession:completionHandler:", "v@:@@@?"),
            ("application:openURL:options:", "B@:@@@"),
            ("application:supportedInterfaceOrientationsForWindow:", "Q@:@@"),
            ("applicationDidBecomeActive:", "v@:@"),
            ("applicationWillResignActive:", "v@:@"),
            ("applicationDidEnterBackground:", "v@:@"),
            ("applicationWillEnterForeground:", "v@:@"),
            ("applicationWillTerminate:", "v@:@"),
        ],
    ),
    (
        "UISceneDelegate",
        &[
            ("scene:willConnectToSession:options:", "v@:@@@"),
            ("sceneDidDisconnect:", "v@:@"),
            ("sceneDidBecomeActive:", "v@:@"),
            ("sceneWillResignActive:", "v@:@"),
            ("sceneWillEnterForeground:", "v@:@"),
            ("sceneDidEnterBackground:", "v@:@"),
            ("scene:openURLContexts:", "v@:@@"),
            ("scene:continueUserActivity:", "v@:@@"),
            ("stateRestorationActivityForScene:", "@@:@"),
        ],
    ),
    (
        "UIWindowSceneDelegate",
        &[
            ("window", "@@:"),
            ("setWindow:", "v@:@"),
            ("windowScene:didUpdateCoordinateSpace:interfaceOrientation:traitCollection:", "v@:@@q@"),
            ("windowScene:performActionForShortcutItem:completionHandler:", "v@:@@@?"),
            ("windowScene:userDidAcceptCloudKitShareWithMetadata:", "v@:@@"),
            ("preferredWindowingControlStyleForScene:", "@@:@"),
            ("supportedInterfaceOrientationsForWindowScene:", "Q@:@"),
        ],
    ),
    (
        "UIScrollViewDelegate",
        &[
            ("scrollViewDidScroll:", "v@:@"),
            ("scrollViewDidZoom:", "v@:@"),
            ("scrollViewWillBeginDragging:", "v@:@"),
            ("scrollViewWillEndDragging:withVelocity:targetContentOffset:", "v@:@{CGPoint=dd}^{CGPoint=dd}"),
            ("scrollViewDidEndDragging:willDecelerate:", "v@:@B"),
            ("scrollViewWillBeginDecelerating:", "v@:@"),
            ("scrollViewDidEndDecelerating:", "v@:@"),
            ("scrollViewDidEndScrollingAnimation:", "v@:@"),
            ("viewForZoomingInScrollView:", "@@:@"),
            ("scrollViewWillBeginZooming:withView:", "v@:@@"),
            ("scrollViewDidEndZooming:withView:atScale:", "v@:@@d"),
            ("scrollViewShouldScrollToTop:", "B@:@"),
            ("scrollViewDidScrollToTop:", "v@:@"),
            ("scrollViewDidChangeAdjustedContentInset:", "v@:@"),
        ],
    ),
    (
        "UITableViewDelegate",
        &[
            ("tableView:willDisplayCell:forRowAtIndexPath:", "v@:@@@"),
            ("tableView:heightForRowAtIndexPath:", "d@:@@"),
            ("tableView:estimatedHeightForRowAtIndexPath:", "d@:@@"),
            ("tableView:estimatedHeightForHeaderInSection:", "d@:@q"),
            ("tableView:estimatedHeightForFooterInSection:", "d@:@q"),
            ("tableView:didSelectRowAtIndexPath:", "v@:@@"),
            ("tableView:didDeselectRowAtIndexPath:", "v@:@@"),
            ("tableView:canPerformPrimaryActionForRowAtIndexPath:", "B@:@@"),
            ("tableView:performPrimaryActionForRowAtIndexPath:", "v@:@@"),
            ("tableView:shouldBeginMultipleSelectionInteractionAtIndexPath:", "B@:@@"),
            ("tableView:didBeginMultipleSelectionInteractionAtIndexPath:", "v@:@@"),
            ("tableViewDidEndMultipleSelectionInteraction:", "v@:@"),
            ("tableView:shouldUpdateFocusInContext:", "B@:@@"),
            ("tableView:didUpdateFocusInContext:withAnimationCoordinator:", "v@:@@@"),
            ("indexPathForPreferredFocusedViewInTableView:", "@@:@"),
        ],
    ),
    (
        "UICollectionViewDelegate",
        &[
            ("collectionView:shouldSelectItemAtIndexPath:", "B@:@@"),
            ("collectionView:didSelectItemAtIndexPath:", "v@:@@"),
            ("collectionView:didDeselectItemAtIndexPath:", "v@:@@"),
            ("collectionView:willDisplayCell:forItemAtIndexPath:", "v@:@@@"),
            ("collectionView:didEndDisplayingCell:forItemAtIndexPath:", "v@:@@@"),
            ("collectionView:canPerformPrimaryActionForItemAtIndexPath:", "B@:@@"),
            ("collectionView:performPrimaryActionForItemAtIndexPath:", "v@:@@"),
            ("collectionView:contextMenuConfigurationForItemsAtIndexPaths:point:", "@@:@@{CGPoint=dd}"),
        ],
    ),
    (
        "UITextViewDelegate",
        &[
            ("textViewShouldBeginEditing:", "B@:@"),
            ("textViewShouldEndEditing:", "B@:@"),
            ("textViewDidBeginEditing:", "v@:@"),
            ("textViewDidEndEditing:", "v@:@"),
            ("textView:shouldChangeTextInRange:replacementText:", "B@:@{_NSRange=QQ}@"),
            ("textView:shouldChangeTextInRanges:replacementText:", "B@:@@@"),
            ("textViewDidChange:", "v@:@"),
            ("textViewDidChangeSelection:", "v@:@"),
            ("textView:editMenuForTextInRanges:suggestedActions:", "@@:@@@"),
            ("textView:willPresentEditMenuWithAnimator:", "v@:@@"),
            ("textView:willDismissEditMenuWithAnimator:", "v@:@@"),
            ("textView:insertInputSuggestion:", "v@:@@"),
            ("textViewWritingToolsWillBegin:", "v@:@"),
            ("textViewWritingToolsDidEnd:", "v@:@"),
            ("textView:writingToolsIgnoredRangesInEnclosingRange:", "@@:@{_NSRange=QQ}"),
        ],
    ),
    (
        "UITextFieldDelegate",
        &[
            ("textFieldShouldBeginEditing:", "B@:@"),
            ("textFieldDidBeginEditing:", "v@:@"),
            ("textFieldShouldEndEditing:", "B@:@"),
            ("textFieldDidEndEditing:", "v@:@"),
            ("textField:shouldChangeCharactersInRange:replacementString:", "B@:@{_NSRange=QQ}@"),
            ("textField:shouldChangeCharactersInRanges:replacementString:", "B@:@@@"),
            ("textFieldDidChangeSelection:", "v@:@"),
            ("textFieldShouldClear:", "B@:@"),
            ("textFieldShouldReturn:", "B@:@"),
            ("textField:editMenuForCharactersInRanges:suggestedActions:", "@@:@@@"),
            ("textField:willPresentEditMenuWithAnimator:", "v@:@@"),
            ("textField:willDismissEditMenuWithAnimator:", "v@:@@"),
            ("textField:insertInputSuggestion:", "v@:@@"),
        ],
    ),
    (
        "UIGestureRecognizerDelegate",
        &[
            ("gestureRecognizerShouldBegin:", "B@:@"),
            ("gestureRecognizer:shouldRecognizeSimultaneouslyWithGestureRecognizer:", "B@:@@"),
            ("gestureRecognizer:shouldRequireFailureOfGestureRecognizer:", "B@:@@"),
            ("gestureRecognizer:shouldBeRequiredToFailByGestureRecognizer:", "B@:@@"),
            ("gestureRecognizer:shouldReceiveTouch:", "B@:@@"),
            ("gestureRecognizer:shouldReceivePress:", "B@:@@"),
            ("gestureRecognizer:shouldReceiveEvent:", "B@:@@"),
        ],
    ),
    (
        "UINavigationControllerDelegate",
        &[
            ("navigationController:willShowViewController:animated:", "v@:@@B"),
            ("navigationController:didShowViewController:animated:", "v@:@@B"),
            ("navigationControllerSupportedInterfaceOrientations:", "Q@:@"),
            ("navigationControllerPreferredInterfaceOrientationForPresentation:", "q@:@"),
            ("navigationController:animationControllerForOperation:fromViewController:toViewController:", "@@:@q@@"),
            ("navigationController:interactionControllerForAnimationController:", "@@:@@"),
        ],
    ),
    (
        "UITabBarControllerDelegate",
        &[
            ("tabBarController:shouldSelectViewController:", "B@:@@"),
            ("tabBarController:didSelectViewController:", "v@:@@"),
            ("tabBarController:shouldSelectTab:", "B@:@@"),
            ("tabBarController:didSelectTab:previousTab:", "v@:@@@"),
        ],
    ),
    (
        "UISplitViewControllerDelegate",
        &[
            ("splitViewController:willChangeToDisplayMode:", "v@:@q"),
            ("splitViewController:collapseSecondaryViewController:ontoPrimaryViewController:", "B@:@@@"),
            ("splitViewController:separateSecondaryViewControllerFromPrimaryViewController:", "@@:@@"),
            ("splitViewController:topColumnForCollapsingToProposedTopColumn:", "q@:@q"),
        ],
    ),
    (
        "UISearchBarDelegate",
        &[
            ("searchBar:textDidChange:", "v@:@@"),
            ("searchBarSearchButtonClicked:", "v@:@"),
            ("searchBarCancelButtonClicked:", "v@:@"),
            ("searchBarBookmarkButtonClicked:", "v@:@"),
            ("searchBar:selectedScopeButtonIndexDidChange:", "v@:@q"),
        ],
    ),
    (
        "UISearchControllerDelegate",
        &[
            ("willPresentSearchController:", "v@:@"),
            ("didPresentSearchController:", "v@:@"),
            ("willDismissSearchController:", "v@:@"),
            ("didDismissSearchController:", "v@:@"),
            ("presentSearchController:", "v@:@"),
        ],
    ),
    (
        "UIPopoverPresentationControllerDelegate",
        &[
            ("prepareForPopoverPresentation:", "v@:@"),
            ("popoverPresentationControllerDidDismissPopover:", "v@:@"),
            (
                "popoverPresentationController:willRepositionPopoverToRect:inView:",
                "v@:@^{CGRect={CGPoint=dd}{CGSize=dd}}^@",
            ),
        ],
    ),
    (
        "UIDocumentPickerDelegate",
        &[
            ("documentPicker:didPickDocumentsAtURLs:", "v@:@@"),
            ("documentPickerWasCancelled:", "v@:@"),
            ("documentPicker:didPickDocumentAtURL:", "v@:@@"),
        ],
    ),
    (
        "UICloudSharingControllerDelegate",
        &[
            ("cloudSharingController:failedToSaveShareWithError:", "v@:@@"),
            ("itemTitleForCloudSharingController:", "@@:@"),
            ("itemThumbnailDataForCloudSharingController:", "@@:@"),
            ("itemTypeForCloudSharingController:", "@@:@"),
            ("cloudSharingControllerDidSaveShare:", "v@:@"),
            ("cloudSharingControllerDidStopSharing:", "v@:@"),
        ],
    ),
    (
        "UIActivityItemSource",
        &[
            ("activityViewControllerPlaceholderItem:", "@@:@"),
            ("activityViewController:itemForActivityType:", "@@:@@"),
            ("activityViewController:subjectForActivityType:", "@@:@@"),
            ("activityViewController:dataTypeIdentifierForActivityType:", "@@:@@"),
            ("activityViewController:thumbnailImageForActivityType:suggestedSize:", "@@:@@{CGSize=dd}"),
            ("activityViewControllerShareRecipients:", "@@:@"),
        ],
    ),
    (
        "UIPrintInteractionControllerDelegate",
        &[
            ("printInteractionControllerParentViewController:", "@@:@"),
            ("printInteractionController:choosePaper:", "@@:@@"),
            ("printInteractionControllerWillPresentPrinterOptions:", "v@:@"),
            ("printInteractionControllerDidDismissPrinterOptions:", "v@:@"),
            ("printInteractionControllerWillStartJob:", "v@:@"),
            ("printInteractionControllerDidFinishJob:", "v@:@"),
        ],
    ),
    (
        "UIPageViewControllerDelegate",
        &[
            ("pageViewController:willTransitionToViewControllers:", "v@:@@"),
            ("pageViewController:didFinishAnimating:previousViewControllers:transitionCompleted:", "v@:@B@B"),
            ("pageViewController:spineLocationForInterfaceOrientation:", "q@:@q"),
        ],
    ),
    (
        "NSTextLayoutManagerDelegate",
        &[
            ("textLayoutManager:textLayoutFragmentForLocation:inTextElement:", "@@:@@@"),
            ("textLayoutManager:shouldBreakLineBeforeLocation:hyphenating:", "B@:@@B"),
            ("textLayoutManager:renderingAttributesForLink:atLocation:defaultAttributes:", "@@:@@@@"),
            ("textLayoutManager:cacheTextAttachmentViewProvider:forTextAttachment:", "v@:@@@"),
            ("textLayoutManager:retrieveCachedTextAttachmentViewProviderForTextAttachment:", "@@:@@"),
        ],
    ),
    (
        "NSTextContentManagerDelegate",
        &[
            ("textContentManager:textElementAtLocation:", "@@:@@"),
            ("textContentManager:shouldEnumerateTextElement:options:", "B@:@@Q"),
        ],
    ),
    (
        "NSTextContentStorageDelegate",
        &[("textContentStorage:textParagraphWithRange:", "@@:@{_NSRange=QQ}")],
    ),
    (
        "NSLayoutManagerDelegate",
        &[
            (
                "layoutManager:shouldGenerateGlyphs:properties:characterIndexes:font:forGlyphRange:",
                "Q@:@^S^q^Q@{_NSRange=QQ}",
            ),
            ("layoutManager:shouldUseAction:forControlCharacterAtIndex:", "q@:@qQ"),
            ("layoutManager:shouldBreakLineByWordBeforeCharacterAtIndex:", "B@:@Q"),
            ("layoutManager:shouldBreakLineByHyphenatingBeforeCharacterAtIndex:", "B@:@Q"),
            ("layoutManager:textContainer:didChangeGeometryFromSize:", "v@:@@{CGSize=dd}"),
            (
                "layoutManager:boundingBoxForControlGlyphAtIndex:forTextContainer:proposedLineFragment:glyphPosition:characterIndex:",
                "{CGRect={CGPoint=dd}{CGSize=dd}}@:@Q@{CGRect={CGPoint=dd}{CGSize=dd}}{CGPoint=dd}Q",
            ),
        ],
    ),
    (
        "UITextInput",
        &[
            ("beginFloatingCursorAtPoint:", "v@:{CGPoint=dd}"),
            ("updateFloatingCursorAtPoint:", "v@:{CGPoint=dd}"),
            ("endFloatingCursor", "v@:"),
            ("caretTransformForPosition:", "{CGAffineTransform=dddddd}@:@"),
            ("unobscuredContentRect", "{CGRect={CGPoint=dd}{CGSize=dd}}@:"),
            ("editMenuForTextRange:suggestedActions:", "@@:@@"),
            ("willPresentEditMenuWithAnimator:", "v@:@"),
            ("willDismissEditMenuWithAnimator:", "v@:@"),
            ("willPresentWritingTools", "v@:"),
            ("didDismissWritingTools", "v@:"),
            ("insertInputSuggestion:", "v@:@"),
            ("insertAdaptiveImageGlyph:replacementRange:", "v@:@@"),
        ],
    ),
    (
        "UITextInputTraits",
        &[
            ("allowsNumberPadPopover", "B@:"),
            ("grammarCheckingType", "q@:"),
            ("mathExpressionCompletionType", "q@:"),
        ],
    ),
];

/// Registers UIKit delegate protocols, companion framework protocols, and large-content edge insets.
pub(super) fn register() {
    for &(name, method_names) in UIKIT_PROTOCOLS {
        register_protocol(name, method_names);
    }
    super::framework_protocols::register();
    let view = runtime::class_named("UIView");
    if view != 0 {
        methods(
            view,
            &[
                ("largeContentImageInsets", view_large_insets as usize),
                ("setLargeContentImageInsets:", view_set_large_insets as usize),
            ],
        );
    }
    let bar_item = runtime::class_named("UIBarItem");
    if bar_item != 0 {
        methods(
            bar_item,
            &[
                ("largeContentSizeImageInsets", item_large_insets as usize),
                ("setLargeContentSizeImageInsets:", item_set_large_insets as usize),
            ],
        );
    }
}

fn read_insets(this: Id, keys: [&'static str; 4]) -> Insets {
    let load = |key: &'static str| property_get(this, key).map(f64::from_bits).unwrap_or(0.0);
    Insets {
        top: load(keys[0]),
        left: load(keys[1]),
        bottom: load(keys[2]),
        right: load(keys[3]),
    }
}

fn store_insets(this: Id, keys: [&'static str; 4], insets: Insets) {
    property_set(this, keys[0], insets.top.to_bits());
    property_set(this, keys[1], insets.left.to_bits());
    property_set(this, keys[2], insets.bottom.to_bits());
    property_set(this, keys[3], insets.right.to_bits());
}

const VIEW_INSET_KEYS: [&str; 4] = [
    "largeContentImageInsets.top",
    "largeContentImageInsets.left",
    "largeContentImageInsets.bottom",
    "largeContentImageInsets.right",
];

const ITEM_INSET_KEYS: [&str; 4] = [
    "largeContentSizeImageInsets.top",
    "largeContentSizeImageInsets.left",
    "largeContentSizeImageInsets.bottom",
    "largeContentSizeImageInsets.right",
];

extern "C" fn view_large_insets(this: Id, _: Sel) -> Insets {
    read_insets(this, VIEW_INSET_KEYS)
}

extern "C" fn view_set_large_insets(this: Id, _: Sel, insets: Insets) {
    store_insets(this, VIEW_INSET_KEYS, insets);
}

extern "C" fn item_large_insets(this: Id, _: Sel) -> Insets {
    read_insets(this, ITEM_INSET_KEYS)
}

extern "C" fn item_set_large_insets(this: Id, _: Sel, insets: Insets) {
    store_insets(this, ITEM_INSET_KEYS, insets);
}
