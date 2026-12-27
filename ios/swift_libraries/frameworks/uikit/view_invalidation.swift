// Marks the parts of a view that need work after a property changes.
//
// Used by custom views with the Invalidating property wrapper.
// Uses UIView invalidation calls.
//
// Main parts, in order: the invalidation kinds, their shorthand names, and the wrapper.

import Foundation

public protocol UIViewInvalidating {
    func invalidate(view: UIView)
}

extension UIView {
    public enum Invalidations {
        public struct Display: UIViewInvalidating {
            public init() {}
            public func invalidate(view: UIView) {
                MainActor.assumeIsolated {
                    view.setNeedsDisplay()
                }
            }
        }

        public struct Layout: UIViewInvalidating {
            public init() {}
            public func invalidate(view: UIView) {
                MainActor.assumeIsolated {
                    view.setNeedsLayout()
                }
            }
        }

        public struct Constraints: UIViewInvalidating {
            public init() {}
            public func invalidate(view: UIView) {
                MainActor.assumeIsolated {
                    view.setNeedsUpdateConstraints()
                }
            }
        }

        public struct IntrinsicContentSize: UIViewInvalidating {
            public init() {}
            public func invalidate(view: UIView) {
                MainActor.assumeIsolated {
                    view.invalidateIntrinsicContentSize()
                }
            }
        }

        public struct Configuration: UIViewInvalidating {
            public init() {}
            public func invalidate(view: UIView) {
                MainActor.assumeIsolated {
                    switch view {
                    case let button as UIButton: button.setNeedsUpdateConfiguration()
                    case let cell as UICollectionViewCell: cell.setNeedsUpdateConfiguration()
                    case let cell as UITableViewCell: cell.setNeedsUpdateConfiguration()
                    case let header as UITableViewHeaderFooterView: header.setNeedsUpdateConfiguration()
                    default: break
                    }
                }
            }
        }

        public struct Properties: UIViewInvalidating {
            public init() {}
            public func invalidate(view: UIView) {
                MainActor.assumeIsolated {
                    view.setNeedsUpdateProperties()
                }
            }
        }

        public struct Tuple<Invalidation1: UIViewInvalidating, Invalidation2: UIViewInvalidating>:
            UIViewInvalidating
        {
            private let first: Invalidation1
            private let second: Invalidation2

            public init(_ invalidation1: Invalidation1, _ invalidation2: Invalidation2) {
                first = invalidation1
                second = invalidation2
            }

            public func invalidate(view: UIView) {
                first.invalidate(view: view)
                second.invalidate(view: view)
            }
        }
    }
}

extension UIViewInvalidating where Self == UIView.Invalidations.Display {
    @_alwaysEmitIntoClient public static var display: UIView.Invalidations.Display { Self() }
}

extension UIViewInvalidating where Self == UIView.Invalidations.Layout {
    @_alwaysEmitIntoClient public static var layout: UIView.Invalidations.Layout { Self() }
}

extension UIViewInvalidating where Self == UIView.Invalidations.Constraints {
    @_alwaysEmitIntoClient public static var constraints: UIView.Invalidations.Constraints { Self() }
}

extension UIViewInvalidating where Self == UIView.Invalidations.IntrinsicContentSize {
    @_alwaysEmitIntoClient public static var intrinsicContentSize: UIView.Invalidations.IntrinsicContentSize { Self() }
}

extension UIViewInvalidating where Self == UIView.Invalidations.Configuration {
    @_alwaysEmitIntoClient public static var configuration: UIView.Invalidations.Configuration { Self() }
}

extension UIViewInvalidating where Self == UIView.Invalidations.Properties {
    @_alwaysEmitIntoClient public static var properties: UIView.Invalidations.Properties { Self() }
}

extension UIView {
    @propertyWrapper public struct Invalidating<Value: Equatable, InvalidationType: UIViewInvalidating> {
        private var value: Value
        private let invalidation: InvalidationType

        @available(*, unavailable, message: "Use this wrapper on a UIView property")
        public var wrappedValue: Value {
            get { value }
            set { value = newValue }
        }

        public init(wrappedValue: Value, _ invalidation: InvalidationType) {
            value = wrappedValue
            self.invalidation = invalidation
        }

        public static subscript<EnclosingSelf: UIView>(
            _enclosingInstance observed: EnclosingSelf,
            wrapped wrappedKeyPath: ReferenceWritableKeyPath<EnclosingSelf, Value>,
            storage storageKeyPath: ReferenceWritableKeyPath<EnclosingSelf, Self>
        ) -> Value {
            get { observed[keyPath: storageKeyPath].value }
            set {
                guard observed[keyPath: storageKeyPath].value != newValue else { return }
                observed[keyPath: storageKeyPath].value = newValue
                observed[keyPath: storageKeyPath].invalidation.invalidate(view: observed)
            }
        }
    }
}

extension UIView.Invalidating {
    public init<
        InvalidationType1: UIViewInvalidating, InvalidationType2: UIViewInvalidating
    >(
        wrappedValue: Value,
        _ invalidation1: InvalidationType1,
        _ invalidation2: InvalidationType2
    ) where InvalidationType == UIView.Invalidations.Tuple<InvalidationType1, InvalidationType2> {
        self.init(wrappedValue: wrappedValue, .init(invalidation1, invalidation2))
    }

    public init<
        InvalidationType1: UIViewInvalidating, InvalidationType2: UIViewInvalidating,
        InvalidationType3: UIViewInvalidating
    >(
        wrappedValue: Value,
        _ invalidation1: InvalidationType1,
        _ invalidation2: InvalidationType2,
        _ invalidation3: InvalidationType3
    ) where InvalidationType == UIView.Invalidations.Tuple<
            UIView.Invalidations.Tuple<InvalidationType1, InvalidationType2>,
            InvalidationType3
        > {
        self.init(wrappedValue: wrappedValue, .init(.init(invalidation1, invalidation2), invalidation3))
    }

    public init<
        InvalidationType1: UIViewInvalidating, InvalidationType2: UIViewInvalidating,
        InvalidationType3: UIViewInvalidating, InvalidationType4: UIViewInvalidating
    >(
        wrappedValue: Value,
        _ invalidation1: InvalidationType1,
        _ invalidation2: InvalidationType2,
        _ invalidation3: InvalidationType3,
        _ invalidation4: InvalidationType4
    ) where InvalidationType == UIView.Invalidations.Tuple<
            UIView.Invalidations.Tuple<InvalidationType1, InvalidationType2>,
            UIView.Invalidations.Tuple<InvalidationType3, InvalidationType4>
        > {
        self.init(
            wrappedValue: wrappedValue,
            .init(.init(invalidation1, invalidation2), .init(invalidation3, invalidation4))
        )
    }

    public init<
        InvalidationType1: UIViewInvalidating, InvalidationType2: UIViewInvalidating,
        InvalidationType3: UIViewInvalidating, InvalidationType4: UIViewInvalidating,
        InvalidationType5: UIViewInvalidating
    >(
        wrappedValue: Value,
        _ invalidation1: InvalidationType1,
        _ invalidation2: InvalidationType2,
        _ invalidation3: InvalidationType3,
        _ invalidation4: InvalidationType4,
        _ invalidation5: InvalidationType5
    ) where InvalidationType == UIView.Invalidations.Tuple<
            UIView.Invalidations.Tuple<
                UIView.Invalidations.Tuple<InvalidationType1, InvalidationType2>,
                UIView.Invalidations.Tuple<InvalidationType3, InvalidationType4>
            >,
            InvalidationType5
        > {
        self.init(
            wrappedValue: wrappedValue,
            .init(.init(.init(invalidation1, invalidation2), .init(invalidation3, invalidation4)), invalidation5)
        )
    }

    public init<
        InvalidationType1: UIViewInvalidating, InvalidationType2: UIViewInvalidating,
        InvalidationType3: UIViewInvalidating, InvalidationType4: UIViewInvalidating,
        InvalidationType5: UIViewInvalidating, InvalidationType6: UIViewInvalidating
    >(
        wrappedValue: Value,
        _ invalidation1: InvalidationType1,
        _ invalidation2: InvalidationType2,
        _ invalidation3: InvalidationType3,
        _ invalidation4: InvalidationType4,
        _ invalidation5: InvalidationType5,
        _ invalidation6: InvalidationType6
    ) where InvalidationType == UIView.Invalidations.Tuple<
            UIView.Invalidations.Tuple<
                UIView.Invalidations.Tuple<InvalidationType1, InvalidationType2>,
                UIView.Invalidations.Tuple<InvalidationType3, InvalidationType4>
            >,
            UIView.Invalidations.Tuple<InvalidationType5, InvalidationType6>
        > {
        self.init(wrappedValue: wrappedValue, .init(
            .init(.init(invalidation1, invalidation2), .init(invalidation3, invalidation4)),
            .init(invalidation5, invalidation6)
        ))
    }

    public init<
        InvalidationType1: UIViewInvalidating, InvalidationType2: UIViewInvalidating,
        InvalidationType3: UIViewInvalidating, InvalidationType4: UIViewInvalidating,
        InvalidationType5: UIViewInvalidating, InvalidationType6: UIViewInvalidating,
        InvalidationType7: UIViewInvalidating
    >(
        wrappedValue: Value,
        _ invalidation1: InvalidationType1,
        _ invalidation2: InvalidationType2,
        _ invalidation3: InvalidationType3,
        _ invalidation4: InvalidationType4,
        _ invalidation5: InvalidationType5,
        _ invalidation6: InvalidationType6,
        _ invalidation7: InvalidationType7
    ) where InvalidationType == UIView.Invalidations.Tuple<
            UIView.Invalidations.Tuple<
                UIView.Invalidations.Tuple<InvalidationType1, InvalidationType2>,
                UIView.Invalidations.Tuple<InvalidationType3, InvalidationType4>
            >,
            UIView.Invalidations.Tuple<
                UIView.Invalidations.Tuple<InvalidationType5, InvalidationType6>,
                InvalidationType7
            >
        > {
        self.init(wrappedValue: wrappedValue, .init(
            .init(.init(invalidation1, invalidation2), .init(invalidation3, invalidation4)),
            .init(.init(invalidation5, invalidation6), invalidation7)
        ))
    }

    public init<
        InvalidationType1: UIViewInvalidating, InvalidationType2: UIViewInvalidating,
        InvalidationType3: UIViewInvalidating, InvalidationType4: UIViewInvalidating,
        InvalidationType5: UIViewInvalidating, InvalidationType6: UIViewInvalidating,
        InvalidationType7: UIViewInvalidating, InvalidationType8: UIViewInvalidating
    >(
        wrappedValue: Value,
        _ invalidation1: InvalidationType1,
        _ invalidation2: InvalidationType2,
        _ invalidation3: InvalidationType3,
        _ invalidation4: InvalidationType4,
        _ invalidation5: InvalidationType5,
        _ invalidation6: InvalidationType6,
        _ invalidation7: InvalidationType7,
        _ invalidation8: InvalidationType8
    ) where InvalidationType == UIView.Invalidations.Tuple<
            UIView.Invalidations.Tuple<
                UIView.Invalidations.Tuple<InvalidationType1, InvalidationType2>,
                UIView.Invalidations.Tuple<InvalidationType3, InvalidationType4>
            >,
            UIView.Invalidations.Tuple<
                UIView.Invalidations.Tuple<InvalidationType5, InvalidationType6>,
                UIView.Invalidations.Tuple<InvalidationType7, InvalidationType8>
            >
        > {
        self.init(wrappedValue: wrappedValue, .init(
            .init(.init(invalidation1, invalidation2), .init(invalidation3, invalidation4)),
            .init(.init(invalidation5, invalidation6), .init(invalidation7, invalidation8))
        ))
    }

    public init<
        InvalidationType1: UIViewInvalidating, InvalidationType2: UIViewInvalidating,
        InvalidationType3: UIViewInvalidating, InvalidationType4: UIViewInvalidating,
        InvalidationType5: UIViewInvalidating, InvalidationType6: UIViewInvalidating,
        InvalidationType7: UIViewInvalidating, InvalidationType8: UIViewInvalidating,
        InvalidationType9: UIViewInvalidating
    >(
        wrappedValue: Value,
        _ invalidation1: InvalidationType1,
        _ invalidation2: InvalidationType2,
        _ invalidation3: InvalidationType3,
        _ invalidation4: InvalidationType4,
        _ invalidation5: InvalidationType5,
        _ invalidation6: InvalidationType6,
        _ invalidation7: InvalidationType7,
        _ invalidation8: InvalidationType8,
        _ invalidation9: InvalidationType9
    ) where InvalidationType == UIView.Invalidations.Tuple<
            UIView.Invalidations.Tuple<
                UIView.Invalidations.Tuple<
                    UIView.Invalidations.Tuple<InvalidationType1, InvalidationType2>,
                    UIView.Invalidations.Tuple<InvalidationType3, InvalidationType4>
                >,
                UIView.Invalidations.Tuple<
                    UIView.Invalidations.Tuple<InvalidationType5, InvalidationType6>,
                    UIView.Invalidations.Tuple<InvalidationType7, InvalidationType8>
                >
            >,
            InvalidationType9
        > {
        self.init(wrappedValue: wrappedValue, .init(
            .init(
                .init(.init(invalidation1, invalidation2), .init(invalidation3, invalidation4)),
                .init(.init(invalidation5, invalidation6), .init(invalidation7, invalidation8))
            ),
            invalidation9
        ))
    }

    public init<
        InvalidationType1: UIViewInvalidating, InvalidationType2: UIViewInvalidating,
        InvalidationType3: UIViewInvalidating, InvalidationType4: UIViewInvalidating,
        InvalidationType5: UIViewInvalidating, InvalidationType6: UIViewInvalidating,
        InvalidationType7: UIViewInvalidating, InvalidationType8: UIViewInvalidating,
        InvalidationType9: UIViewInvalidating, InvalidationType10: UIViewInvalidating
    >(
        wrappedValue: Value,
        _ invalidation1: InvalidationType1,
        _ invalidation2: InvalidationType2,
        _ invalidation3: InvalidationType3,
        _ invalidation4: InvalidationType4,
        _ invalidation5: InvalidationType5,
        _ invalidation6: InvalidationType6,
        _ invalidation7: InvalidationType7,
        _ invalidation8: InvalidationType8,
        _ invalidation9: InvalidationType9,
        _ invalidation10: InvalidationType10
    ) where InvalidationType == UIView.Invalidations.Tuple<
            UIView.Invalidations.Tuple<
                UIView.Invalidations.Tuple<
                    UIView.Invalidations.Tuple<InvalidationType1, InvalidationType2>,
                    UIView.Invalidations.Tuple<InvalidationType3, InvalidationType4>
                >,
                UIView.Invalidations.Tuple<
                    UIView.Invalidations.Tuple<InvalidationType5, InvalidationType6>,
                    UIView.Invalidations.Tuple<InvalidationType7, InvalidationType8>
                >
            >,
            UIView.Invalidations.Tuple<InvalidationType9, InvalidationType10>
        > {
        self.init(wrappedValue: wrappedValue, .init(
            .init(
                .init(.init(invalidation1, invalidation2), .init(invalidation3, invalidation4)),
                .init(.init(invalidation5, invalidation6), .init(invalidation7, invalidation8))
            ),
            .init(invalidation9, invalidation10)
        ))
    }
}

