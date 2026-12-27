// Connects UIKit text editing, selection, and focus to SwiftUI values.
//
// Used by TextField, SecureField, and TextEditor.
// Uses UIKit delegates and the shared focus target.
//
// Main parts, in order: entry configuration, text field, text view, and selection conversion.

import CoreGraphics
import Foundation
import UIKit

struct EntryConfiguration {
    var source: TextControlSource
    var prompt: Text? = nil
    var axis: Axis? = nil
    var selection: Binding<TextSelection?>? = nil
    var secure = false
    var editing: (Bool) -> Void = { _ in }
    var commit: () -> Void = {}
}

@MainActor private final class EntryDelegate: NSObject, UITextFieldDelegate, UITextViewDelegate {
    var configuration: EntryConfiguration?
    var plainSelection: Binding<TextSelection?>?
    var attributedChange: ((NSAttributedString, NSRange) -> Void)?
    var attributedSelection: ((NSRange) -> Void)?
    var settings = TextControlSettings()
    weak var focus: FocusTarget?
    var usesNewline = true
    var latestModel: String?
    var updating = false

    func textFieldDidBeginEditing(_ textField: UITextField) { edit(true) }

    func textFieldDidEndEditing(_ textField: UITextField) {
        let source = configuration?.source
        source?.finish(textField.text ?? "")
        if source?.keepsDraft == true { textField.text = source?.read() }
        edit(false)
    }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        _ = textField.resignFirstResponder()
        submit()
        return true
    }

    func textFieldDidChangeSelection(_ textField: UITextField) {
        guard !updating, textField.markedTextRange == nil,
              let range = textField.selectedTextRange else { return }
        let offset = textField.offset(from: textField.beginningOfDocument, to: range.start)
        let length = textField.offset(from: range.start, to: range.end)
        writeSelection(NSRange(location: offset, length: length), in: textField.text ?? "")
    }

    func textViewDidBeginEditing(_ textView: UITextView) { edit(true) }

    func textViewDidEndEditing(_ textView: UITextView) {
        configuration?.source.finish(textView.text ?? "")
        edit(false)
    }

    func textViewDidChange(_ textView: UITextView) {
        guard !updating, textView.markedTextRange == nil else { return }
        if let attributedChange, let text = textView.attributedText {
            attributedChange(text, textView.selectedRange)
        } else {
            configuration?.source.change(textView.text ?? "")
        }
        textViewDidChangeSelection(textView)
    }

    func textViewDidChangeSelection(_ textView: UITextView) {
        guard !updating, textView.markedTextRange == nil else { return }
        if let attributedSelection {
            attributedSelection(textView.selectedRange)
        } else {
            writeSelection(textView.selectedRange, in: textView.text ?? "")
        }
    }

    func textView(_ textView: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String) -> Bool {
        guard text == "\n", !usesNewline else { return true }
        _ = textView.resignFirstResponder()
        submit()
        return false
    }

    private func edit(_ editing: Bool) {
        configuration?.editing(editing)
        focus?.notify(editing)
    }

    private func submit() {
        configuration?.commit()
        settings.submit(.text)
    }

    private func writeSelection(_ range: NSRange, in text: String) {
        guard let plainSelection, let indices = Range(range, in: text) else { return }
        let selection = TextSelection(range: indices)
        if plainSelection.wrappedValue != selection {
            plainSelection.wrappedValue = selection
        }
    }
}

struct NativeTextEntry: View {
    let configuration: EntryConfiguration
    let title: Text?
    let border: UITextField.BorderStyle
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let model = view.value
            if !model.configuration.secure, model.configuration.axis == .vertical {
                return make(NativeTextArea(configuration: model.configuration, title: model.title,
                                           bordered: model.border != .none), "multiline field", inputs)
            }
            let node = inputs.node
            let field = node.kept["text field"] as? UITextField ?? UITextField(frame: .zero)
            let delegate = entryDelegate(inputs, configuration: model.configuration)
            node.kept["text field"] = field
            field.delegate = delegate
            let environment = inputs.environment
            let settings = environment.textControlSettings
            field.borderStyle = model.border
            field.isSecureTextEntry = model.configuration.secure
            field.isEnabled = environment.isEnabled
            field.placeholder = (model.configuration.prompt ?? model.title)?._resolveText(in: environment)
            field.accessibilityLabel = model.title?._resolveText(in: environment)
            field.font = (environment.font ?? .body).uiFont(at: environment.dynamicTypeSize)
            field.textColor = ForegroundStyle().paint(in: environment).color?.uiColor ?? .label
            field.textAlignment = entryAlignment(environment)
            field.tintColor = environment.controlTint
            field.keyboardType = settings.keyboard
            field.autocapitalizationType = settings.capitalization?.value ?? .sentences
            field.autocorrectionType = correction(settings)
            field.textContentType = settings.contentType.map { UITextContentType(rawValue: $0) }
            field.returnKeyType = settings.submitLabel.value
            let shape = environment.installedTextInputBorder
            if model.border != .none && shape != .automatic { field.borderStyle = .none }
            let value = node.reading { model.configuration.source.read() }
            delegate.updating = true
            if field.markedTextRange == nil && (!field.isFirstResponder ||
                !model.configuration.source.keepsDraft || delegate.latestModel != value) {
                if field.text != value { field.text = value }
            }
            delegate.latestModel = value
            if field.markedTextRange == nil,
               let selection = node.reading({ model.configuration.selection?.wrappedValue }),
               let range = selectionRange(selection, in: field.text ?? ""),
               let start = field.position(from: field.beginningOfDocument, offset: range.location),
               let end = field.position(from: start, offset: range.length) {
                field.selectedTextRange = field.textRange(from: start, to: end)
            }
            delegate.updating = false
            ControlEvents.attach(to: field, in: node, for: .editingChanged).change = { [weak field, weak delegate] _ in
                guard let field, field.markedTextRange == nil else { return }
                model.configuration.source.change(field.text ?? "")
                delegate?.latestModel = model.configuration.source.read()
            }
            let native = Item.showing(field, inputs) { offer in
                let size = field.intrinsicContentSize
                let height = max(size.height, field.font?.lineHeight ?? 20)
                return CGSize(width: offer.width ?? max(idealFieldWidth(field), size.width), height: height)
            }
            return _ViewOutputs(items: {
                [native.placed { place, look, host, draw in
                    draw(place, look, host)
                    if model.border != .none, shape != .automatic {
                        field.layer.cornerRadius = shape == .capsule ? place.rectangle.size.height / 2 : 8
                        field.layer.borderWidth = 1
                        field.layer.borderColor = UIColor.separator.cgColor
                    } else {
                        field.layer.borderWidth = 0
                    }
                    if let focus = environment.nativeFocusTarget { focus.nativeResponder = field }
                }]
            })
        }
    }
}

struct NativeTextArea: View {
    var configuration: EntryConfiguration?
    var title: Text?
    var bordered = false
    var rich: Binding<AttributedString>?
    var richSelection: Binding<AttributedTextSelection>?
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let model = view.value
            let node = inputs.node
            let area = node.kept["text area"] as? UITextView ?? UITextView(frame: .zero, textContainer: nil)
            let delegate = entryDelegate(inputs, configuration: model.configuration)
            node.kept["text area"] = area
            area.delegate = delegate
            let environment = inputs.environment
            let settings = environment.textControlSettings
            let isEditor = model.title == nil && model.configuration?.axis != .vertical
            let title = model.title?._resolveText(in: environment)
            let prompt = model.configuration?.prompt?._resolveText(in: environment) ?? title
            let typeface = (environment.font ?? .body).uiFont(at: environment.dynamicTypeSize)
            area.font = typeface
            area.textColor = ForegroundStyle().paint(in: environment).color?.uiColor ?? .label
            area.textAlignment = entryAlignment(environment)
            area.tintColor = environment.controlTint
            area.keyboardType = settings.keyboard
            area.autocapitalizationType = settings.capitalization?.value ?? .sentences
            area.autocorrectionType = correction(settings)
            area.textContentType = settings.contentType.map { UITextContentType(rawValue: $0) }
            area.returnKeyType = settings.submitLabel.value
            area.isFindInteractionEnabled = isEditor && !settings.findDisabled && environment.findContext != nil
            if area.isFindInteractionEnabled, let presented = environment.findContext?.isPresented {
                let requested = node.reading { presented.wrappedValue }
                let previous = node.kept["find request"] as? Bool
                node.kept["find request"] = requested
                if previous != requested {
                    node.kept["find pending"] = true
                    node.updates.afterwards { [weak area, weak node] in
                        node?.kept["find pending"] = nil
                        guard let interaction = area?.findInteraction else { return }
                        if requested { interaction.presentFindNavigator(showingReplace: false) }
                        else { interaction.dismissFindNavigator() }
                    }
                }
                node.updates.watch(node) { [weak area, weak node] in
                    guard let node, node.kept["find pending"] == nil,
                        let shown = area?.findInteraction?.isFindNavigatorVisible,
                        shown != (node.kept["find request"] as? Bool) else { return }
                    node.kept["find request"] = shown
                    if presented.wrappedValue != shown { presented.wrappedValue = shown }
                }
            } else {
                node.kept["find request"] = nil
            }
            if let behavior = settings.writing, let native = UIWritingToolsBehavior(rawValue: behavior.rawValue) {
                area.writingToolsBehavior = native
            }
            area.isEditable = environment.isEnabled
            area.isSelectable = environment.isEnabled
            area.isScrollEnabled = isEditor || environment.lineLimit != nil
            area.accessibilityLabel = title
            area.backgroundColor = .clear
            area.layer.borderWidth = model.bordered ? 1 : 0
            area.layer.borderColor = UIColor.separator.cgColor
            area.layer.cornerRadius = model.bordered ? 8 : 0
            area.textContainer.lineFragmentPadding = isEditor ? 5 : 0
            if !isEditor { area.textContainerInset = UIEdgeInsets(top: 0, left: 0, bottom: 0, right: 0) }
            delegate.usesNewline = isEditor || settings.submitActions.isEmpty
            delegate.updating = true
            let text: String
            if let rich = model.rich {
                let value = node.reading { rich.wrappedValue }
                let attributed = NSAttributedString(value)
                text = attributed.string
                if area.markedTextRange == nil, area.attributedText != attributed { area.attributedText = attributed }
                area.allowsEditingTextAttributes = true
                delegate.attributedChange = { attributed, range in
                    let changed = AttributedString(attributed)
                    rich.wrappedValue = changed
                    model.richSelection?.wrappedValue = attributedSelection(range, text: changed)
                }
                delegate.attributedSelection = { range in
                    guard let selection = model.richSelection else { return }
                    selection.wrappedValue = attributedSelection(range, text: rich.wrappedValue)
                }
                if let selection = node.reading({ model.richSelection?.wrappedValue }),
                   let range = selection.nativeRange(in: value), area.selectedRange != range {
                    area.selectedRange = range
                }
            } else {
                delegate.attributedChange = nil
                delegate.attributedSelection = nil
                text = node.reading { model.configuration?.source.read() ?? "" }
                if area.markedTextRange == nil, area.text != text { area.text = text }
                if let selection = node.reading({ model.configuration?.selection?.wrappedValue }),
                   let range = selectionRange(selection, in: text), area.selectedRange != range {
                    area.selectedRange = range
                }
            }
            delegate.updating = false
            let placeholder = node.kept["editor placeholder"] as? UILabel ?? UILabel(frame: .zero)
            node.kept["editor placeholder"] = placeholder
            placeholder.font = typeface
            placeholder.textColor = .placeholderText
            placeholder.text = prompt
            placeholder.textAlignment = area.textAlignment
            placeholder.isUserInteractionEnabled = false
            placeholder.isAccessibilityElement = false
            let item = Item.showing(area, inputs) { offer in
                let width = offer.width ?? 100
                if isEditor { return CGSize(width: width, height: offer.height ?? 100) }
                let size = area.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude))
                let maximum = environment.lineLimit.map { CGFloat($0) * typeface.lineHeight } ?? size.height
                return CGSize(width: width, height: max(typeface.lineHeight, min(size.height, maximum)))
            }.placed { place, look, host, draw in
                draw(place, look, host)
                if let focus = environment.nativeFocusTarget { focus.nativeResponder = area }
                if text.isEmpty, prompt != nil {
                    let rect = place.rectangle
                    host.show(placeholder, CGRect(rect.left, rect.top, rect.size.width, typeface.lineHeight),
                              look, inputs)
                }
            }
            return _ViewOutputs(items: { [item] })
        }
    }
}

@MainActor private func entryDelegate(_ inputs: _ViewInputs, configuration: EntryConfiguration?) -> EntryDelegate {
    let node = inputs.node
    let delegate = node.kept["entry delegate"] as? EntryDelegate ?? EntryDelegate()
    node.kept["entry delegate"] = delegate
    delegate.configuration = configuration
    delegate.plainSelection = configuration?.selection
    delegate.focus = inputs.environment.nativeFocusTarget
    delegate.settings = inputs.environment.textControlSettings
    return delegate
}

private func correction(_ settings: TextControlSettings) -> UITextAutocorrectionType {
    guard let disabled = settings.autocorrectionDisabled else { return .default }
    return disabled ? .no : .yes
}

private func entryAlignment(_ environment: EnvironmentValues) -> NSTextAlignment {
    switch environment.multilineTextAlignment {
    case .center: return .center
    case .leading: return .natural
    case .trailing: return environment.layoutDirection == .rightToLeft ? .left : .right
    }
}

@MainActor private func idealFieldWidth(_ field: UITextField) -> CGFloat {
    return (field.text?.isEmpty == false ? field.text?.count : field.placeholder?.count).map {
        max(10, CGFloat($0) * (field.font?.pointSize ?? 17) * 0.54)
    } ?? 10
}

private func selectionRange(_ selection: TextSelection, in text: String) -> NSRange? {
    switch selection.indices {
    case let .selection(indices): return NSRange(indices, in: text)
    case let .multiSelection(indices):
        return indices.ranges.first.map { NSRange($0, in: text) }
    }
}
