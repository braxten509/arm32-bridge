//! Companion framework delegate protocol registrations outside UIKit.
//!
//! Used by `super::missing_protocols::register`. Registers Objective-C protocols with their method
//! lists so runtime protocol reflection finds delegate methods across companion frameworks.
//!
//! Uses `crate::apple::shared::object::register_protocol`.
//!
//! Main parts, in order: `FRAMEWORK_PROTOCOLS` table and `register`.

use crate::apple::shared::object::register_protocol;

const FRAMEWORK_PROTOCOLS: &[(&str, &[(&str, &str)])] = &[
    // QuartzCore, SpriteKit, SceneKit
    (
        "CALayerDelegate",
        &[
            ("displayLayer:", "v@:@"),
            ("drawLayer:inContext:", "v@:@^{CGContext=}"),
            ("layerWillDraw:", "v@:@"),
            ("layoutSublayersOfLayer:", "v@:@"),
            ("actionForLayer:forKey:", "@@:@@"),
        ],
    ),
    (
        "CAMetalDisplayLinkDelegate",
        &[("metalDisplayLink:needsUpdate:", "v@:@@")],
    ),
    ("SKViewDelegate", &[("view:shouldRenderAtTime:", "B@:@d")]),
    (
        "SCNNodeRendererDelegate",
        &[("renderNode:renderer:arguments:", "v@:@@@")],
    ),
    (
        "SCNProgramDelegate",
        &[
            ("program:bindValueForSymbol:atLocation:programID:renderer:", "B@:@@II@"),
            (
                "program:unbindValueForSymbol:atLocation:programID:renderer:",
                "v@:@@II@",
            ),
            ("program:handleError:", "v@:@@"),
            ("programIsOpaque:", "B@:@"),
        ],
    ),
    (
        "SCNSceneExportDelegate",
        &[("writeImage:withSceneDocumentURL:originalImageURL:", "@@:@@@")],
    ),
    // WebKit & SafariServices
    (
        "WKNavigationDelegate",
        &[
            ("webView:decidePolicyForNavigationAction:decisionHandler:", "v@:@@@?"),
            ("webView:decidePolicyForNavigationResponse:decisionHandler:", "v@:@@@?"),
            ("webView:didStartProvisionalNavigation:", "v@:@@"),
            ("webView:didCommitNavigation:", "v@:@@"),
            ("webView:didFinishNavigation:", "v@:@@"),
            ("webView:didFailNavigation:withError:", "v@:@@@"),
            ("webView:didFailProvisionalNavigation:withError:", "v@:@@@"),
            (
                "webView:didReceiveAuthenticationChallenge:completionHandler:",
                "v@:@@@?",
            ),
            ("webView:authenticationChallenge:shouldAllowDeprecatedTLS:", "v@:@@@?"),
            ("webViewWebContentProcessDidTerminate:", "v@:@"),
        ],
    ),
    (
        "WKUIDelegate",
        &[
            (
                "webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:",
                "@@:@@@@",
            ),
            ("webViewDidClose:", "v@:@"),
            (
                "webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:",
                "v@:@@@@?",
            ),
            (
                "webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:",
                "v@:@@@@?",
            ),
            (
                "webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:",
                "v@:@@@@@?",
            ),
            (
                "webView:contextMenuConfigurationForElement:completionHandler:",
                "v@:@@@?",
            ),
            ("webView:insertInputSuggestion:", "v@:@@"),
        ],
    ),
    (
        "WKDownloadDelegate",
        &[
            (
                "download:decideDestinationUsingResponse:suggestedFilename:completionHandler:",
                "v@:@@@@?",
            ),
            (
                "download:willPerformHTTPRedirection:newRequest:decisionHandler:",
                "v@:@@@@?",
            ),
            (
                "download:didReceiveAuthenticationChallenge:completionHandler:",
                "v@:@@@?",
            ),
            ("downloadDidFinish:", "v@:@"),
            ("download:didFailWithError:resumeData:", "v@:@@@"),
            ("download:decidePlaceholderPolicy:", "v@:@@?"),
            ("download:didReceivePlaceholderURL:completionHandler:", "v@:@@@?"),
            ("download:didReceiveFinalURL:", "v@:@@"),
        ],
    ),
    (
        "SFSafariViewControllerDelegate",
        &[
            ("safariViewController:activityItemsForURL:title:", "@@:@@@"),
            ("safariViewController:excludedActivityTypesForURL:title:", "@@:@@@"),
            ("safariViewControllerDidFinish:", "v@:@"),
            ("safariViewController:didCompleteInitialLoad:", "v@:@B"),
            ("safariViewController:initialLoadDidRedirectToURL:", "v@:@@"),
        ],
    ),
    // PDFKit & CoreText
    (
        "PDFDocumentDelegate",
        &[
            ("documentDidUnlock:", "v@:@"),
            ("documentDidBeginDocumentFind:", "v@:@"),
            ("documentDidEndDocumentFind:", "v@:@"),
            ("documentDidBeginPageFind:", "v@:@"),
            ("documentDidEndPageFind:", "v@:@"),
            ("documentDidFindMatch:", "v@:@"),
            ("didMatchString:", "v@:@"),
            ("classForPage", "#@:"),
            ("classForAnnotationType:", "#@:@"),
            ("classForAnnotationClass:", "#@:#"),
        ],
    ),
    (
        "PDFViewDelegate",
        &[
            ("PDFViewWillClickOnLink:withURL:", "v@:@@"),
            ("PDFViewParentViewController", "@@:"),
            ("PDFViewPerformFind:", "v@:@"),
            ("PDFViewPerformGoToPage:", "v@:@"),
            ("PDFViewOpenPDF:forRemoteGoToAction:", "v@:@@"),
        ],
    ),
    (
        "CTAdaptiveImageProviding",
        &[(
            "imageForProposedSize:scaleFactor:imageOffset:imageSize:",
            "^{CGImage=}@:{CGSize=dd}d^{CGPoint=dd}^{CGSize=dd}",
        )],
    ),
    // Foundation networking, file presenters, activities, predicates
    (
        "NSURLSessionDelegate",
        &[
            ("URLSession:didBecomeInvalidWithError:", "v@:@@"),
            ("URLSession:didReceiveChallenge:completionHandler:", "v@:@@@?"),
            ("URLSessionDidFinishEventsForBackgroundURLSession:", "v@:@"),
        ],
    ),
    (
        "NSURLSessionTaskDelegate",
        &[
            ("URLSession:didCreateTask:", "v@:@@"),
            ("URLSession:task:willBeginDelayedRequest:completionHandler:", "v@:@@@@?"),
            (
                "URLSession:task:willPerformHTTPRedirection:newRequest:completionHandler:",
                "v@:@@@@@?",
            ),
            ("URLSession:task:didReceiveChallenge:completionHandler:", "v@:@@@@?"),
            ("URLSession:task:needNewBodyStream:", "v@:@@@?"),
            (
                "URLSession:task:needNewBodyStreamFromOffset:completionHandler:",
                "v@:@@q@?",
            ),
            (
                "URLSession:task:didSendBodyData:totalBytesSent:totalBytesExpectedToSend:",
                "v@:@@qqq",
            ),
            ("URLSession:task:didFinishCollectingMetrics:", "v@:@@@"),
            ("URLSession:task:didCompleteWithError:", "v@:@@@"),
            ("URLSession:task:didReceiveInformationalResponse:", "v@:@@@"),
        ],
    ),
    (
        "NSURLSessionDataDelegate",
        &[
            ("URLSession:dataTask:didReceiveResponse:completionHandler:", "v@:@@@@?"),
            ("URLSession:dataTask:didBecomeDownloadTask:", "v@:@@@"),
            ("URLSession:dataTask:didBecomeStreamTask:", "v@:@@@"),
            ("URLSession:dataTask:didReceiveData:", "v@:@@@"),
            ("URLSession:dataTask:willCacheResponse:completionHandler:", "v@:@@@@?"),
        ],
    ),
    (
        "NSURLSessionDownloadDelegate",
        &[
            ("URLSession:downloadTask:didFinishDownloadingToURL:", "v@:@@@"),
            (
                "URLSession:downloadTask:didWriteData:totalBytesWritten:totalBytesExpectedToWrite:",
                "v@:@@qqq",
            ),
            (
                "URLSession:downloadTask:didResumeAtOffset:expectedTotalBytes:",
                "v@:@@qq",
            ),
        ],
    ),
    (
        "NSURLSessionStreamDelegate",
        &[
            ("URLSession:readClosedForStreamTask:", "v@:@@"),
            ("URLSession:writeClosedForStreamTask:", "v@:@@"),
            ("URLSession:betterRouteDiscoveredForStreamTask:", "v@:@@"),
            ("URLSession:streamTask:didBecomeInputStream:outputStream:", "v@:@@@@"),
        ],
    ),
    (
        "NSURLSessionWebSocketDelegate",
        &[
            ("URLSession:webSocketTask:didOpenWithProtocol:", "v@:@@@"),
            ("URLSession:webSocketTask:didCloseWithCode:reason:", "v@:@@q@"),
        ],
    ),
    (
        "NSFilePresenter",
        &[
            ("presentedItemURL", "@@:"),
            ("presentedItemOperationQueue", "@@:"),
            ("accommodatePresentedItemDeletionWithCompletionHandler:", "v@:@?"),
            ("accommodatePresentedItemEvictionWithCompletionHandler:", "v@:@?"),
            ("presentedItemDidChange", "v@:"),
            ("observedPresentedItemUbiquityAttributes", "@@:"),
            ("presentedItemDidChangeUbiquityAttributes:", "v@:@"),
        ],
    ),
    (
        "NSUserActivityDelegate",
        &[
            ("userActivityWillSave:", "v@:@"),
            ("userActivityWasContinued:", "v@:@"),
            ("userActivity:didReceiveInputStream:outputStream:", "v@:@@@"),
        ],
    ),
    (
        "NSPredicateValidating",
        &[
            ("visitPredicate:error:", "B@:@^@"),
            ("visitExpression:error:", "B@:@^@"),
            ("visitOperatorType:error:", "B@:Q^@"),
            ("visitExpressionKeyPath:scope:key:error:", "B@:@@@^@"),
        ],
    ),
    // System & service delegates
    (
        "CLLocationManagerDelegate",
        &[
            ("locationManager:didUpdateLocations:", "v@:@@"),
            ("locationManager:didFailWithError:", "v@:@@"),
            ("locationManagerDidChangeAuthorization:", "v@:@"),
            ("locationManager:didDetermineState:forRegion:", "v@:@q@"),
            ("locationManager:didRangeBeacons:inRegion:", "v@:@@@"),
            ("locationManager:didRangeBeacons:satisfyingConstraint:", "v@:@@@"),
            ("locationManager:didFailRangingBeaconsForConstraint:error:", "v@:@@@"),
            ("locationManager:rangingBeaconsDidFailForRegion:withError:", "v@:@@@"),
            ("locationManager:didVisit:", "v@:@@"),
        ],
    ),
    (
        "UNUserNotificationCenterDelegate",
        &[
            (
                "userNotificationCenter:willPresentNotification:withCompletionHandler:",
                "v@:@@@?",
            ),
            (
                "userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:",
                "v@:@@@?",
            ),
            ("userNotificationCenter:openSettingsForNotification:", "v@:@@"),
        ],
    ),
    (
        "LAEnvironmentObserver",
        &[("environment:stateDidChangeFromOldState:", "v@:@@")],
    ),
    (
        "SKOverlayDelegate",
        &[
            ("storeOverlay:didFailToLoadWithError:", "v@:@@"),
            ("storeOverlay:willStartPresentation:", "v@:@@"),
            ("storeOverlay:didFinishPresentation:", "v@:@@"),
            ("storeOverlay:willStartDismissal:", "v@:@@"),
            ("storeOverlay:didFinishDismissal:", "v@:@@"),
        ],
    ),
    (
        "SKPaymentQueueDelegate",
        &[
            ("paymentQueue:shouldContinueTransaction:inStorefront:", "B@:@@@"),
            ("paymentQueueShouldShowPriceConsent:", "B@:@"),
        ],
    ),
    (
        "SKPaymentTransactionObserver",
        &[
            ("paymentQueue:updatedTransactions:", "v@:@@"),
            ("paymentQueue:removedTransactions:", "v@:@@"),
            ("paymentQueue:restoreCompletedTransactionsFailedWithError:", "v@:@@"),
            ("paymentQueueRestoreCompletedTransactionsFinished:", "v@:@"),
            ("paymentQueue:shouldAddStorePayment:forProduct:", "B@:@@@"),
            ("paymentQueueDidChangeStorefront:", "v@:@"),
        ],
    ),
    (
        "GKMatchDelegate",
        &[
            ("match:didReceiveData:fromRemotePlayer:", "v@:@@@"),
            ("match:didReceiveData:forRecipient:fromRemotePlayer:", "v@:@@@@"),
            ("match:player:didChangeConnectionState:", "v@:@@q"),
            ("match:didFailWithError:", "v@:@@"),
            ("match:shouldReinviteDisconnectedPlayer:", "B@:@@"),
        ],
    ),
    (
        "GKChallengeListener",
        &[
            ("player:wantsToPlayChallenge:", "v@:@@"),
            ("player:didReceiveChallenge:", "v@:@@"),
            ("player:didCompleteChallenge:issuedByFriend:", "v@:@@@"),
            ("player:issuedChallengeWasCompleted:byFriend:", "v@:@@@"),
        ],
    ),
    (
        "GKInviteEventListener",
        &[
            ("player:didAcceptInvite:", "v@:@@"),
            ("player:didRequestMatchWithRecipients:", "v@:@@"),
            ("player:didRequestMatchWithPlayers:", "v@:@@"),
        ],
    ),
    (
        "GKTurnBasedEventListener",
        &[
            ("player:receivedTurnEventForMatch:didBecomeActive:", "v@:@@B"),
            ("player:matchEnded:", "v@:@@"),
            ("player:didRequestMatchWithOtherPlayers:", "v@:@@"),
            ("player:didRequestMatchWithPlayers:", "v@:@@"),
            ("player:wantsToQuitMatch:", "v@:@@"),
            ("player:receivedExchangeRequest:forMatch:", "v@:@@@"),
            ("player:receivedExchangeCancellation:forMatch:", "v@:@@@"),
            (
                "player:receivedExchangeReplies:forCompletedExchange:forMatch:",
                "v@:@@@@",
            ),
        ],
    ),
    (
        "GKSavedGameListener",
        &[
            ("player:didModifySavedGame:", "v@:@@"),
            ("player:hasConflictingSavedGames:", "v@:@@"),
        ],
    ),
];

/// Registers delegate protocols for companion frameworks outside UIKit.
pub(super) fn register() {
    for &(name, method_names) in FRAMEWORK_PROTOCOLS {
        register_protocol(name, method_names);
    }
}
