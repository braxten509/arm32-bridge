// Runs a whole app that is just one view.
//
// Used by playground-style programs, which hand their view over instead of declaring an app.
// Uses the ordinary app and window types.
//
// Main parts, in order: the entry point, and the app around the view.

public enum __App {
    public static func run<Root: View>(_ rootView: Root) -> Never {
        onMain {
            SingleViewApp.shown = AnyView(rootView)
            SingleViewApp.main()
        }
        fatalError("the app's run loop ended")
    }
}

private struct SingleViewApp: App {
    static var shown = AnyView(EmptyView())

    var body: some Scene {
        WindowGroup { SingleViewApp.shown }
    }
}
