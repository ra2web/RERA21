import UIKit

/// Bridges iOS 27's mandatory UIScene lifecycle to winit 0.30.13, which creates
/// its `WinitUIWindow` without a `UIWindowScene` and listens for legacy
/// `UIApplication` lifecycle notifications.
final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    static weak var shared: SceneDelegate?
    fileprivate static weak var pendingWindow: UIWindow?

    var window: UIWindow?
    private weak var activeScene: UIWindowScene?
    private var postedResumedForScene = false

    /// The rendering window can be created before the scene is connected, retaining the
    /// screen's portrait insets even in landscape. Sample a scene-native window while
    /// hidden, only on scene changes. It never hosts content, receives input or becomes key.
    private func updateTouchInsets(for scene: UIWindowScene) {
        let reference = UIWindow(windowScene: scene)
        let height = reference.bounds.height
        guard height > 0 else { return }
        let insets = reference.safeAreaInsets
        func logical(_ value: CGFloat) -> Int32 {
            Int32((max(0, value) * 960 / height).rounded(.up))
        }
        // Landscape safe areas are symmetric, but the sensor housing is on
        // only one edge. Locate the physical top of the screen after rotation.
        let fixed = scene.screen.fixedCoordinateSpace
        let sensor = reference.convert(
            CGPoint(x: fixed.bounds.midX, y: fixed.bounds.minY), from: fixed
        )
        let onLeft = sensor.x < reference.bounds.midX
        // The production panel reaches both right corners even when the
        // cutout is on the left. Keep its outer keys inside the rounded edge.
        let right = onLeft ? insets.right / 2 : insets.right
        rera21_ios_update_touch_insets(
            onLeft ? logical(insets.left) : 0, logical(insets.top),
            logical(right), logical(insets.bottom)
        )
    }

    func scene(
        _ scene: UIScene,
        willConnectTo session: UISceneSession,
        options connectionOptions: UIScene.ConnectionOptions
    ) {
        guard let windowScene = scene as? UIWindowScene else { return }
        Self.shared = self
        activeScene = windowScene
        if let pending = Self.pendingWindow {
            attach(window: pending, to: windowScene)
        }
    }

    func sceneDidBecomeActive(_ scene: UIScene) {
        guard let windowScene = scene as? UIWindowScene else { return }
        Self.shared = self
        activeScene = windowScene
        if let pending = Self.pendingWindow {
            attach(window: pending, to: windowScene)
        }
        updateTouchInsets(for: windowScene)
        if !postedResumedForScene {
            postedResumedForScene = true
            IPadInputController.shared.setAppActive(true)
            IPadInputController.shared.updateSystemGesturePreferences()
            NotificationCenter.default.post(
                name: UIApplication.didBecomeActiveNotification,
                object: UIApplication.shared
            )
        }
    }

    func sceneWillResignActive(_ scene: UIScene) {
        postedResumedForScene = false
        IPadInputController.shared.setAppActive(false)
        IPadInputController.shared.resetTransientState()
        NotificationCenter.default.post(
            name: UIApplication.willResignActiveNotification,
            object: UIApplication.shared
        )
    }

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        if !IPadInputController.shared.handlePressesBegan(presses, with: event) {
            super.pressesBegan(presses, with: event)
        }
    }

    override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        if !IPadInputController.shared.handlePressesEnded(presses, with: event) {
            super.pressesEnded(presses, with: event)
        }
    }

    override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        if !IPadInputController.shared.handlePressesCancelled(presses, with: event) {
            super.pressesCancelled(presses, with: event)
        }
    }

    func sceneDidEnterBackground(_ scene: UIScene) {
        NotificationCenter.default.post(
            name: UIApplication.didEnterBackgroundNotification,
            object: UIApplication.shared
        )
    }

    func sceneWillEnterForeground(_ scene: UIScene) {
        NotificationCenter.default.post(
            name: UIApplication.willEnterForegroundNotification,
            object: UIApplication.shared
        )
    }

    func windowScene(
        _ windowScene: UIWindowScene,
        didUpdate previousCoordinateSpace: UICoordinateSpace,
        interfaceOrientation previousInterfaceOrientation: UIInterfaceOrientation,
        traitCollection previousTraitCollection: UITraitCollection
    ) {
        guard let winitWindow = self.window else { return }
        let bounds = windowScene.coordinateSpace.bounds
        winitWindow.frame = bounds
        if let rootView = winitWindow.rootViewController?.view {
            rootView.frame = bounds
            rootView.contentScaleFactor = windowScene.screen.scale
            rootView.setNeedsLayout()
        }
        updateTouchInsets(for: windowScene)
    }

    fileprivate func attach(view: UIView) {
        guard let winitWindow = view.window else {
            NSLog("RERA21 SceneDelegate: UIView has no UIWindow yet")
            return
        }
        if let windowScene = activeScene {
            attach(window: winitWindow, to: windowScene)
        } else {
            Self.pendingWindow = winitWindow
        }
    }

    private func attach(window winitWindow: UIWindow, to windowScene: UIWindowScene) {
        Self.pendingWindow = nil
        if winitWindow.windowScene !== windowScene {
            winitWindow.windowScene = windowScene
        }
        let bounds = windowScene.coordinateSpace.bounds
        winitWindow.frame = bounds
        if let rootView = winitWindow.rootViewController?.view {
            rootView.frame = bounds
            rootView.contentScaleFactor = windowScene.screen.scale
            IPadInputController.shared.install(
                on: rootView,
                viewController: winitWindow.rootViewController,
                windowScene: windowScene
            )
        }
        IPadInputController.shared.startKeyboardMonitoring()
        IPadInputController.shared.startMouseMonitoring()
        winitWindow.makeKeyAndVisible()
        IPadInputController.shared.updateSystemGesturePreferences()
        self.window = winitWindow
        updateTouchInsets(for: windowScene)
        NSLog(
            "RERA21 SceneDelegate: attached WinitUIWindow \(Int(bounds.width))x\(Int(bounds.height))@\(Int(windowScene.screen.scale))x"
        )
    }
}

@_cdecl("rera21_ios_attach_view")
public func rera21_ios_attach_view(_ uiViewPtr: UnsafeMutableRawPointer?) {
    guard let uiViewPtr else { return }
    let view = Unmanaged<UIView>.fromOpaque(uiViewPtr).takeUnretainedValue()
    view.isMultipleTouchEnabled = true
    IPadInputController.shared.installIndirectTouchFilter(on: view)
    if let delegate = SceneDelegate.shared {
        delegate.attach(view: view)
    } else if let winitWindow = view.window {
        SceneDelegate.pendingWindow = winitWindow
        NSLog("RERA21 SceneDelegate: queued WinitUIWindow until scene connects")
    } else {
        NSLog("RERA21 SceneDelegate: shared delegate and UIWindow not ready during attach")
    }
}
