// Keeps UIKit search fields in step with SwiftUI search bindings.
//
// Used by navigation pages that declare a search field.
// Uses the search controller, its text field, and the view tree's update queue.
//
// Main parts, in order: search events, tokens and selection, page placement, and scope buttons.

import UIKit

@MainActor
final class NavigationSearchDriver: NSObject, UISearchControllerDelegate, UISearchResultsUpdating, UISearchBarDelegate {
    let controller = UISearchController(searchResultsController: nil)
    weak var node: Node?
    weak var page: NavigationPage?
    private var field: SearchFieldRecord?
    private var settings = SearchPageSettings()
    private var isApplying = false
    private var isQueued = false
    private var signedTokens: [AnyHashable] = []
    private var tokenLabels: [String] = []
    private var lastFocus: Bool?
    private var handledSelection: TextSelection?
    private var suppressSuggestions = false
    private(set) var active = false

    init(node: Node) {
        self.node = node
        super.init()
        controller.delegate = self
        controller.searchResultsUpdater = self
        controller.searchBar.delegate = self
        controller.obscuresBackgroundDuringPresentation = false
        controller.searchBar.autocapitalizationType = .none
    }

    func apply(_ field: SearchFieldRecord, _ settings: SearchPageSettings, page: NavigationPage) {
        self.field = field
        self.settings = settings
        self.page = page
        let request = field.request
        let bar = controller.searchBar
        isApplying = true
        defer { isApplying = false }
        controller.hidesNavigationBarDuringPresentation = settings.presentation != .avoidHidingContent
        let prompt = request.prompt?._resolveText(in: field.environment)
        if bar.placeholder != prompt { bar.placeholder = prompt }
        let text = request.text.wrappedValue
        if bar.text != text { bar.text = text }
        let textField = bar.searchTextField
        repaintTokens(field)
        applySelection(text, field: textField)
        let wantsFocus = settings.focus?.read()
        let presented = request.presented?.wrappedValue
        if wantsFocus != lastFocus || presented.map({ $0 != active }) == true {
            lastFocus = wantsFocus
            guard !isQueued else { return }
            isQueued = true
            node?.updates.afterwards { [weak self] in
                onMain {
                    guard let self else { return }
                    self.isQueued = false
                    guard self.page?.viewIfLoaded?.window != nil else { return }
                    let wantsFocus = self.settings.focus?.read()
                    let presented = self.field?.request.presented?.wrappedValue
                    if presented == false { self.setActive(false) }
                    else if presented == true || wantsFocus == true { self.setActive(true) }
                    if wantsFocus == true { self.controller.searchBar.becomeFirstResponder() }
                    else if wantsFocus == false { self.controller.searchBar.resignFirstResponder() }
                }
            }
        }
    }

    func activationItem() -> UIBarButtonItem {
        return UIBarButtonItem(image: UIImage(systemName: "magnifyingglass"), style: .plain, target: self,
                               action: #selector(activate))
    }

    @objc private func activate() { setActive(true) }

    func dismiss() {
        guard let field else { return }
        if !field.request.text.wrappedValue.isEmpty { field.request.text.wrappedValue = "" }
        field.request.tokens?.remove([])
        setActive(false)
    }

    func complete(text: String?, token: Any?) {
        guard let field else { return }
        if let text, field.request.text.wrappedValue != text { field.request.text.wrappedValue = text }
        if let token {
            field.request.tokens?.select(token)
            field.request.text.wrappedValue = ""
        }
        suppressSuggestions = true
        node?.updates.arrangeSoon()
    }

    private func setActive(_ value: Bool) {
        if controller.isActive != value { controller.isActive = value }
        if value { controller.searchBar.becomeFirstResponder() }
        else { controller.searchBar.resignFirstResponder() }
        notePresentation(value)
    }

    private func notePresentation(_ value: Bool) {
        let changed = active != value
        active = value
        if changed { suppressSuggestions = false }
        if let presented = field?.request.presented, presented.wrappedValue != value { presented.wrappedValue = value }
        if changed { node?.becomeStale() }
    }

    func willPresentSearchController(_ searchController: UISearchController) { notePresentation(true) }
    func didDismissSearchController(_ searchController: UISearchController) { notePresentation(false) }

    func searchBarTextDidBeginEditing(_ searchBar: UISearchBar) {
        notePresentation(true)
        settings.focus?.write(true)
    }

    func searchBarTextDidEndEditing(_ searchBar: UISearchBar) { settings.focus?.write(false) }
    func searchBarCancelButtonClicked(_ searchBar: UISearchBar) { dismiss() }

    func searchBarSearchButtonClicked(_ searchBar: UISearchBar) {
        suppressSuggestions = true
        searchBar.resignFirstResponder()
        node?.updates.arrangeSoon()
    }

    func updateSearchResults(for searchController: UISearchController) {
        guard !isApplying, let field else { return }
        let bar = searchController.searchBar
        let text = bar.text ?? ""
        if text != field.request.text.wrappedValue {
            field.request.text.wrappedValue = text
            suppressSuggestions = false
        }
        let textField = bar.searchTextField
        let retained = textField.tokens.compactMap { $0.representedObject as? SearchTokenObject }
        if retained.map(\.identity) != signedTokens {
            field.request.tokens?.remove(Set(retained.map(\.identity)))
            signedTokens = retained.map(\.identity)
        }
        updateSelection(text, field: textField)
        node?.updates.arrangeSoon()
    }

    private func repaintTokens(_ field: SearchFieldRecord) {
        guard let bindings = field.request.tokens else { return }
        let tokens = bindings.current(field.environment)
        let textField = controller.searchBar.searchTextField
        if tokens.map(\.identity) != signedTokens || tokens.map(\.label) != tokenLabels {
            signedTokens = tokens.map(\.identity)
            tokenLabels = tokens.map(\.label)
            textField.tokens = tokens.map { token in
                let made = UISearchToken(icon: nil, text: token.label)
                made.representedObject = SearchTokenObject(identity: token.identity)
                return made
            }
        }
    }

    private func applySelection(_ text: String, field: UISearchTextField) {
        guard let selection = settings.selection?.wrappedValue, selection != handledSelection,
              case let .selection(range) = selection.indices,
              let start = range.lowerBound.samePosition(in: text.utf16),
              let end = range.upperBound.samePosition(in: text.utf16) else { return }
        let distance = text.utf16.distance(from: text.utf16.startIndex, to: start)
        let length = text.utf16.distance(from: start, to: end)
        if let first = field.position(from: field.beginningOfDocument, offset: distance),
           let last = field.position(from: first, offset: length) {
            field.selectedTextRange = field.textRange(from: first, to: last)
            handledSelection = selection
        }
    }

    private func updateSelection(_ text: String, field: UISearchTextField) {
        guard let binding = settings.selection, let range = field.selectedTextRange else { return }
        let first = field.offset(from: field.beginningOfDocument, to: range.start)
        let last = field.offset(from: field.beginningOfDocument, to: range.end)
        guard first >= 0, last >= first, last <= text.utf16.count,
              let start = String.Index(text.utf16.index(text.utf16.startIndex, offsetBy: first), within: text),
              let end = String.Index(text.utf16.index(text.utf16.startIndex, offsetBy: last), within: text)
        else { return }
        let selection = TextSelection(range: start..<end)
        handledSelection = selection
        if binding.wrappedValue != selection { binding.wrappedValue = selection }
    }

    func accessoryContent() -> [Item] {
        guard let field else { return [] }
        var items: [Item] = []
        let hasText = !field.request.text.wrappedValue.isEmpty
        let showsScope = active && (settings.scopeActivation != .onTextEntry || hasText)
        if showsScope { items += settings.scopes?.items() ?? [] }
        if active && !suppressSuggestions && !settings.hidden.contains(.content) {
            items += settings.suggestions?.items() ?? []
            let tokens = field.request.tokens?.offered(field.environment) ?? []
            if !tokens.isEmpty { items += field.suggestions.items() }
        }
        return items
    }
}

private final class SearchTokenObject: NSObject {
    let identity: AnyHashable
    init(identity: AnyHashable) { self.identity = identity }
}

@MainActor
extension NavigationPage {
    func applySearch(visible: Bool) {
        var settings = SearchPageSettings(field: inheritedSearch)
        outputs.preference(NavigationSearchKey.self).forEach { $0(&settings) }
        guard visible, let field = settings.field else {
            if navigationItem.searchController != nil { navigationItem.searchController = nil }
            search = nil
            return
        }
        let driver = field.driver
        search = driver
        definesPresentationContext = true
        if navigationItem.searchController !== driver.controller { navigationItem.searchController = driver.controller }
        let collapses = !field.request.placement.always && settings.toolbar != .minimize
        if navigationItem.hidesSearchBarWhenScrolling != collapses {
            navigationItem.hidesSearchBarWhenScrolling = collapses
        }
        driver.apply(field, settings, page: self)
    }
}

nonisolated struct SearchScopeBar<Value: Hashable, Choices: View>: View {
    let selection: Binding<Value>
    let choices: Choices

    var body: some View {
        return _VariadicView.Tree(SearchScopeRows(selection: selection)) { choices }
    }
}

private struct SearchScopeRows<Value: Hashable>: _VariadicView_UnaryViewRoot {
    let selection: Binding<Value>

    func body(children: _VariadicView.Children) -> some View {
        return HStack(spacing: 2) { ForEach(children) { child in choice(child) } }
            .padding(2)
            .background(Color(uiColor: .secondarySystemFill))
            .padding(.horizontal, 16)
    }

    @ViewBuilder private func choice(_ child: _VariadicView.Children.Element) -> some View {
        if case let .tagged(value) = child[TagValueTraitKey<Value>.self] {
            let isChosen = selection.wrappedValue == value
            Button { selection.wrappedValue = value } label: {
                child.frame(maxWidth: .infinity).padding(.vertical, 5)
                    .background(isChosen ? Color(uiColor: .systemBackground) : Color.clear)
            }
        }
    }
}

func navigationSearchLayout(_ contents: [Item], _ accessories: [Item], spacing: CGFloat = 0) -> Item {
    let content = layered(contents, .center)
    func height(_ item: Item, width: CGFloat?) -> CGFloat {
        return item.size(ProposedViewSize(width: width, height: nil)).height
    }
    func accessoryHeight(_ width: CGFloat?) -> CGFloat {
        return accessories.reduce(0) { $0 + height($1, width: width) + spacing }
    }
    return Item(size: { offer in
        let own = content.size(offer)
        let top = accessoryHeight(offer.width)
        let width = accessories.map { $0.size(ProposedViewSize(width: offer.width, height: nil)).width }.max() ?? 0
        return CGSize(width: offer.width ?? max(own.width, width), height: offer.height ?? top + own.height)
    }, place: { place, look, host in
        let frame = place.rectangle
        var top = frame.top
        for accessory in accessories {
            let room = CGRect(frame.left, top, frame.size.width, height(accessory, width: frame.size.width))
            accessory.place(aligned(accessory, ProposedViewSize(room.size), in: room, .center), look, host)
            top += room.size.height + spacing
        }
        let rest = CGRect(frame.left, top, frame.size.width, max(0, frame.bottom - top))
        content.place(aligned(content, ProposedViewSize(rest.size), in: rest, .center), look, host)
    })
}
