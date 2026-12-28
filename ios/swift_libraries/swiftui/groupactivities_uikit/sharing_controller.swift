// The screen that would invite people to share an activity. It says that it can't and ends as canceled.
//
// Used by games that offer SharePlay from UIKit.
// Uses the GroupActivities layer.
//
// Main parts, in order: the result, the controller, and its plain screen.

@_exported import GroupActivities
import UIKit

public enum GroupActivitySharingResult {
    case success
    case cancelled
}

extension GroupActivitySharingResult: Equatable {}
extension GroupActivitySharingResult: Hashable {}

prefix operator >>

@MainActor public class GroupActivitySharingController: UIViewController {
    private var waiting: [CheckedContinuation<GroupActivitySharingResult, Never>] = []
    private var isDone = false
    private var style = UIModalPresentationStyle.formSheet

    @objc override dynamic public var modalPresentationStyle: UIModalPresentationStyle {
        get { return style }
        set { style = newValue }
    }

    public var result: GroupActivitySharingResult {
        get async {
            if isDone { return .cancelled }
            return await withCheckedContinuation { waiting.append($0) }
        }
    }

    /// No call is there to share `activity` in, so this never comes back with a controller.
    public init<ActivityType>(_ activity: ActivityType) throws where ActivityType: GroupActivity {
        super.init(nibName: nil, bundle: nil)
        throw NSError(domain: "GroupActivities.GroupActivitySharingController", code: 1)
    }

    /// The handler is not run: it prepares an activity for a sharing that can't happen.
    public init<ActivityType>(
        preparationHandler: @escaping () async throws -> ActivityType
    ) where ActivityType: GroupActivity {
        super.init(nibName: nil, bundle: nil)
    }

    /// Shares the activity an item provider carries; with no call it shows the same plain screen.
    public init(itemProvider: NSItemProvider) {
        super.init(nibName: nil, bundle: nil)
    }

    public required init?(coder: NSCoder) { super.init(coder: coder) }

    @objc override dynamic public func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        let words = UILabel()
        words.text = "SharePlay is not available on this device."
        words.numberOfLines = 0
        words.textAlignment = .center
        let close = UIButton(type: .system)
        close.setTitle("Close", for: .normal)
        close.addTarget(self, action: #selector(closed), for: .touchUpInside)
        let stack = UIStackView(arrangedSubviews: [words, close])
        stack.axis = .vertical
        stack.spacing = 16
        stack.frame = view.bounds.insetBy(dx: 24, dy: 80)
        stack.autoresizingMask = [.flexibleWidth]
        view.addSubview(stack)
    }

    @objc override dynamic public func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
    }

    override public func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        finish()
    }

    @objc private func closed() {
        dismiss(animated: true)
        finish()
    }

    private func finish() {
        isDone = true
        for continuation in waiting { continuation.resume(returning: .cancelled) }
        waiting = []
    }
}
