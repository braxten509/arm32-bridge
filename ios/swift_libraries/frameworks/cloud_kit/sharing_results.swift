// The `Result` blocks of the operations about sharing, users, subscriptions and deletions.
//
// Used by Swift games and this layer's calls. Uses the block store of `operation_results.swift` and
// the block names of `operation_blocks.swift`.
//
// Main parts, in order: deletions of zone changes, subscriptions, sharing, then users and web tokens.

import Foundation

extension CKFetchRecordZoneChangesOperation {
    public var recordWithIDWasDeletedBlock: ((CKRecord.ID, CKRecord.RecordType) -> Void)? {
        get { kept(self, "recordWasDeleted") }
        @inline(never) set {
            keep(self, "recordWasDeleted", newValue)
            let messages = blocks(self, ZoneChangesBlocks.self)
            if let block = newValue {
                let made: (CKRecord.ID, NSString) -> Void = { id, type in
                    block(id, type as String)
                }
                messages.recordWithIDWasDeletedBlockOfGameBridge = made
            } else {
                messages.recordWithIDWasDeletedBlockOfGameBridge = nil
            }
        }
    }
}

// MARK: Subscriptions

extension CKFetchSubscriptionsOperation {
    public var perSubscriptionResultBlock: ((CKSubscription.ID, Result<CKSubscription, Error>) -> Void)? {
        get { kept(self, "perSubscription") }
        @inline(never) set {
            keep(self, "perSubscription", newValue)
            let messages = blocks(self, FetchSubscriptionsBlocks.self)
            if let block = newValue {
                let made: (CKSubscription?, NSString?, NSError?) -> Void = { subscription, id, error in
                    if let id { block(id as String, result(subscription, error)) }
                }
                messages.perSubscriptionCompletionBlock = made
            } else {
                messages.perSubscriptionCompletionBlock = nil
            }
        }
    }

    public var fetchSubscriptionCompletionBlock: (([CKSubscription.ID: CKSubscription]?, Error?) -> Void)? {
        get { kept(self, "fetchSubscriptionCompletion") }
        @inline(never) set {
            keep(self, "fetchSubscriptionCompletion", newValue)
            installEnd()
        }
    }

    public var fetchSubscriptionsResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "fetchSubscriptionsResult") }
        @inline(never) set {
            keep(self, "fetchSubscriptionsResult", newValue)
            installEnd()
        }
    }

    /// Both of the blocks above end the operation, and it has one Objective-C block for that.
    private func installEnd() {
        let completion = fetchSubscriptionCompletionBlock
        let ending = fetchSubscriptionsResultBlock
        let messages = blocks(self, FetchSubscriptionsBlocks.self)
        if completion == nil && ending == nil {
            messages.fetchSubscriptionCompletionBlock = nil
            return
        }
        messages.fetchSubscriptionCompletionBlock = { found, error in
            completion?(found as? [String: CKSubscription], error.map(swiftError))
            ending?(outcome(error))
        }
    }
}

extension CKModifySubscriptionsOperation {
    public var perSubscriptionSaveBlock: ((CKSubscription.ID, Result<CKSubscription, Error>) -> Void)? {
        get { kept(self, "perSubscriptionSave") }
        @inline(never) set {
            keep(self, "perSubscriptionSave", newValue)
            let messages = blocks(self, ModifySubscriptionsBlocks.self)
            if let block = newValue {
                let made: (NSString, CKSubscription?, NSError?) -> Void = { id, subscription, error in
                    block(id as String, result(subscription, error))
                }
                messages.perSubscriptionSaveBlockOfGameBridge = made
            } else {
                messages.perSubscriptionSaveBlockOfGameBridge = nil
            }
        }
    }

    public var perSubscriptionDeleteBlock: ((CKSubscription.ID, Result<Void, Error>) -> Void)? {
        get { kept(self, "perSubscriptionDelete") }
        @inline(never) set {
            keep(self, "perSubscriptionDelete", newValue)
            let messages = blocks(self, ModifySubscriptionsBlocks.self)
            if let block = newValue {
                let made: (NSString, NSError?) -> Void = { id, error in
                    block(id as String, outcome(error))
                }
                messages.perSubscriptionDeleteBlockOfGameBridge = made
            } else {
                messages.perSubscriptionDeleteBlockOfGameBridge = nil
            }
        }
    }

    public var modifySubscriptionsCompletionBlock: (([CKSubscription]?, [CKSubscription.ID]?, Error?) -> Void)? {
        get { kept(self, "modifySubscriptionsCompletion") }
        @inline(never) set {
            keep(self, "modifySubscriptionsCompletion", newValue)
            installEnd()
        }
    }

    public var modifySubscriptionsResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "modifySubscriptionsResult") }
        @inline(never) set {
            keep(self, "modifySubscriptionsResult", newValue)
            installEnd()
        }
    }

    private func installEnd() {
        let completion = modifySubscriptionsCompletionBlock
        let ending = modifySubscriptionsResultBlock
        let messages = blocks(self, ModifySubscriptionsBlocks.self)
        if completion == nil && ending == nil {
            messages.modifySubscriptionsCompletionBlock = nil
            return
        }
        messages.modifySubscriptionsCompletionBlock = { saved, deleted, error in
            completion?(saved as? [CKSubscription], deleted as? [String], error.map(swiftError))
            ending?(outcome(error))
        }
    }
}

// MARK: Sharing

extension CKFetchShareMetadataOperation {
    public var perShareMetadataResultBlock: ((URL, Result<CKShare.Metadata, Error>) -> Void)? {
        get { kept(self, "perShareMetadata") }
        @inline(never) set {
            keep(self, "perShareMetadata", newValue)
            let messages = blocks(self, ShareBlocks.self)
            if let block = newValue {
                let made: (NSURL, CKShare.Metadata?, NSError?) -> Void = { url, metadata, error in
                    block(url as URL, result(metadata, error))
                }
                messages.perShareMetadataBlock = made
            } else {
                messages.perShareMetadataBlock = nil
            }
        }
    }

    public var fetchShareMetadataResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "shareMetadataResult") }
        @inline(never) set {
            keep(self, "shareMetadataResult", newValue)
            let messages = blocks(self, ShareBlocks.self)
            if let block = newValue {
                let made: (NSError?) -> Void = { error in
                    block(outcome(error))
                }
                messages.fetchShareMetadataCompletionBlock = made
            } else {
                messages.fetchShareMetadataCompletionBlock = nil
            }
        }
    }
}

extension CKAcceptSharesOperation {
    public var perShareResultBlock: ((CKShare.Metadata, Result<CKShare, Error>) -> Void)? {
        get { kept(self, "perShare") }
        @inline(never) set {
            keep(self, "perShare", newValue)
            let messages = blocks(self, ShareBlocks.self)
            if let block = newValue {
                let made: (CKShare.Metadata, CKShare?, NSError?) -> Void = { metadata, share, error in
                    block(metadata, result(share, error))
                }
                messages.perShareCompletionBlock = made
            } else {
                messages.perShareCompletionBlock = nil
            }
        }
    }

    public var acceptSharesResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "acceptSharesResult") }
        @inline(never) set {
            keep(self, "acceptSharesResult", newValue)
            let messages = blocks(self, ShareBlocks.self)
            if let block = newValue {
                let made: (NSError?) -> Void = { error in
                    block(outcome(error))
                }
                messages.acceptSharesCompletionBlock = made
            } else {
                messages.acceptSharesCompletionBlock = nil
            }
        }
    }
}

extension CKFetchShareParticipantsOperation {
    public var perShareParticipantResultBlock: (
        (CKUserIdentity.LookupInfo, Result<CKShare.Participant, Error>) -> Void
    )? {
        get { kept(self, "perParticipant") }
        @inline(never) set {
            keep(self, "perParticipant", newValue)
            let messages = blocks(self, ShareBlocks.self)
            if let block = newValue {
                let made: (CKUserIdentity.LookupInfo, CKShare.Participant?, NSError?) -> Void = { info, participant, error in
                    block(info, result(participant, error))
                }
                messages.perShareParticipantCompletionBlock = made
            } else {
                messages.perShareParticipantCompletionBlock = nil
            }
        }
    }

    public var fetchShareParticipantsResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "participantsResult") }
        @inline(never) set {
            keep(self, "participantsResult", newValue)
            let messages = blocks(self, ShareBlocks.self)
            if let block = newValue {
                let made: (NSError?) -> Void = { error in
                    block(outcome(error))
                }
                messages.fetchShareParticipantsCompletionBlock = made
            } else {
                messages.fetchShareParticipantsCompletionBlock = nil
            }
        }
    }
}

extension CKShareRequestAccessOperation {
    public var perShareAccessRequestResultBlock: ((URL, Result<Void, Error>) -> Void)? {
        get { kept(self, "perAccessRequest") }
        @inline(never) set {
            keep(self, "perAccessRequest", newValue)
            let messages = blocks(self, ShareBlocks.self)
            if let block = newValue {
                let made: (NSURL, NSError?) -> Void = { url, error in
                    block(url as URL, outcome(error))
                }
                messages.perShareAccessRequestCompletionBlock = made
            } else {
                messages.perShareAccessRequestCompletionBlock = nil
            }
        }
    }

    public var shareAccessRequestResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "accessRequestResult") }
        @inline(never) set {
            keep(self, "accessRequestResult", newValue)
            let messages = blocks(self, ShareBlocks.self)
            if let block = newValue {
                let made: (NSError?) -> Void = { error in
                    block(outcome(error))
                }
                messages.shareAccessRequestCompletionBlock = made
            } else {
                messages.shareAccessRequestCompletionBlock = nil
            }
        }
    }
}

// MARK: Users and web tokens

extension CKDiscoverAllUserIdentitiesOperation {
    public var discoverAllUserIdentitiesResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "discoverAllResult") }
        @inline(never) set {
            keep(self, "discoverAllResult", newValue)
            let messages = blocks(self, OtherBlocks.self)
            if let block = newValue {
                let made: (NSError?) -> Void = { error in
                    block(outcome(error))
                }
                messages.discoverAllUserIdentitiesCompletionBlock = made
            } else {
                messages.discoverAllUserIdentitiesCompletionBlock = nil
            }
        }
    }
}

extension CKDiscoverUserIdentitiesOperation {
    public var discoverUserIdentitiesResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "discoverResult") }
        @inline(never) set {
            keep(self, "discoverResult", newValue)
            let messages = blocks(self, OtherBlocks.self)
            if let block = newValue {
                let made: (NSError?) -> Void = { error in
                    block(outcome(error))
                }
                messages.discoverUserIdentitiesCompletionBlock = made
            } else {
                messages.discoverUserIdentitiesCompletionBlock = nil
            }
        }
    }
}

extension CKFetchWebAuthTokenOperation {
    public var fetchWebAuthTokenResultBlock: ((Result<String, Error>) -> Void)? {
        get { kept(self, "webTokenResult") }
        @inline(never) set {
            keep(self, "webTokenResult", newValue)
            let messages = blocks(self, OtherBlocks.self)
            if let block = newValue {
                let made: (NSString?, NSError?) -> Void = { token, error in
                    block(result(token as String?, error))
                }
                messages.fetchWebAuthTokenCompletionBlock = made
            } else {
                messages.fetchWebAuthTokenCompletionBlock = nil
            }
        }
    }
}
