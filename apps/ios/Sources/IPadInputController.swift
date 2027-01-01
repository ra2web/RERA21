import AVFoundation
import Darwin
import GameController
import ObjectiveC.runtime
import UIKit
import UIKit.UIGestureRecognizerSubclass

private let modShiftBit: UInt8 = 1
private let modCtrlBit: UInt8 = 2
private let modAltBit: UInt8 = 4
private let modSuperBit: UInt8 = 8

private func modifierBits(from flags: UIKeyModifierFlags) -> UInt8 {
    var bits: UInt8 = 0
    if flags.contains(.shift) { bits |= modShiftBit }
    if flags.contains(.control) { bits |= modCtrlBit }
    if flags.contains(.alternate) { bits |= modAltBit }
    if flags.contains(.command) { bits |= modSuperBit }
    return bits
}

private func modifierBits(from keyboardInput: GCKeyboardInput) -> UInt8 {
    var bits: UInt8 = 0
    if keyboardInput.button(forKeyCode: .leftShift)?.isPressed == true
        || keyboardInput.button(forKeyCode: .rightShift)?.isPressed == true
    {
        bits |= modShiftBit
    }
    if keyboardInput.button(forKeyCode: .leftControl)?.isPressed == true
        || keyboardInput.button(forKeyCode: .rightControl)?.isPressed == true
    {
        bits |= modCtrlBit
    }
    if keyboardInput.button(forKeyCode: .leftAlt)?.isPressed == true
        || keyboardInput.button(forKeyCode: .rightAlt)?.isPressed == true
    {
        bits |= modAltBit
    }
    if keyboardInput.button(forKeyCode: .leftGUI)?.isPressed == true
        || keyboardInput.button(forKeyCode: .rightGUI)?.isPressed == true
    {
        bits |= modSuperBit
    }
    return bits
}

private func physicalPoint(of location: CGPoint, in view: UIView) -> (Double, Double) {
    let scale = Double(view.contentScaleFactor)
    return (Double(location.x) * scale, Double(location.y) * scale)
}

/// Captures indirect pointer (trackpad / mouse) clicks and drags while ignoring
/// direct finger touches and Apple Pencil so `WinitView` continues driving touch controls.
private final class IndirectPointerGestureRecognizer: UIGestureRecognizer {
    private var activeTouch: UITouch?
    private(set) var activeButtons: UInt8 = 0
    var onSyncModifiers: ((UIKeyModifierFlags) -> Void)?
    var isPointerLocked: (() -> Bool)?
    var onPointerPress: (() -> Void)?

    override init(target: Any?, action: Selector?) {
        super.init(target: target, action: action)
        allowedTouchTypes = [NSNumber(value: UITouch.TouchType.indirectPointer.rawValue)]
        delaysTouchesBegan = true
        delaysTouchesEnded = true
        cancelsTouchesInView = true
    }

    private func buttonMaskBits(for event: UIEvent?) -> UInt8 {
        guard let mask = event?.buttonMask else { return 0 }
        var bits: UInt8 = 0
        if mask.contains(.primary) { bits |= 1 << 0 }
        if mask.contains(.secondary) { bits |= 1 << 1 }
        if mask.contains(.button(3)) { bits |= 1 << 2 }
        if mask.contains(.button(4)) { bits |= 1 << 3 }
        if mask.contains(.button(5)) { bits |= 1 << 4 }
        return bits
    }

    private func syncButtons(to targetBits: UInt8) {
        for button: UInt8 in 0..<5 {
            let bit = UInt8(1 << button)
            let wasDown = (activeButtons & bit) != 0
            let isDown = (targetBits & bit) != 0
            if wasDown != isDown {
                if isDown {
                    activeButtons |= bit
                } else {
                    activeButtons &= ~bit
                }
                rera21_ios_mouse_button(button, isDown)
            }
        }
    }

    private func releaseAllButtons() {
        syncButtons(to: 0)
    }

    func forceRelease() {
        activeTouch = nil
        releaseAllButtons()
        if state == .began || state == .changed {
            state = .cancelled
        }
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        if isPointerLocked?() == true {
            for touch in touches {
                ignore(touch, for: event)
            }
            if activeTouch == nil {
                state = .failed
            }
            return
        }
        var matched: UITouch?
        for touch in touches {
            if touch.type != .indirectPointer {
                ignore(touch, for: event)
            } else if matched == nil && activeTouch == nil {
                matched = touch
            }
        }
        guard let touch = matched else {
            if activeTouch == nil {
                state = .failed
            }
            return
        }
        guard let view = self.view else {
            state = .failed
            return
        }
        activeTouch = touch
        onSyncModifiers?(event.modifierFlags)
        let (x, y) = physicalPoint(of: touch.location(in: view), in: view)
        rera21_ios_cursor_moved(x, y)
        var targetBits = buttonMaskBits(for: event)
        if targetBits == 0 {
            // Tap-to-click on trackpad can arrive with an empty buttonMask.
            targetBits = 1 << 0
        }
        syncButtons(to: activeButtons | targetBits)
        onPointerPress?()
        state = .began
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
        guard let active = activeTouch, touches.contains(active), let view = self.view else {
            return
        }
        onSyncModifiers?(event.modifierFlags)
        let (x, y) = physicalPoint(of: active.location(in: view), in: view)
        rera21_ios_cursor_moved(x, y)
        let maskBits = buttonMaskBits(for: event)
        if maskBits != 0 {
            syncButtons(to: maskBits)
        }
        state = .changed
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
        guard let active = activeTouch, touches.contains(active) else {
            return
        }
        if let view = self.view {
            onSyncModifiers?(event.modifierFlags)
            let (x, y) = physicalPoint(of: active.location(in: view), in: view)
            rera21_ios_cursor_moved(x, y)
        }
        activeTouch = nil
        releaseAllButtons()
        state = .ended
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
        guard let active = activeTouch, touches.contains(active) else {
            return
        }
        activeTouch = nil
        releaseAllButtons()
        state = .cancelled
    }

    override func reset() {
        super.reset()
        activeTouch = nil
        releaseAllButtons()
    }
}

/// Bridges iPadOS hardware keyboard (`GCKeyboard` + `UIPress` fallback),
/// trackpad/mouse pointer (`UIHoverGestureRecognizer` + `IndirectPointerGestureRecognizer`),
/// two-finger scroll / mouse wheel (`UIPanGestureRecognizer.allowedScrollTypesMask`),
/// trackpad pinch zoom, and system pointer hiding (`UIPointerInteraction`).
final class IPadInputController: NSObject, UIGestureRecognizerDelegate, UIPointerInteractionDelegate {
    static let shared = IPadInputController()

    private static var filteredTouchClasses: Set<ObjectIdentifier> = []

    private weak var attachedView: UIView?
    private weak var attachedViewController: UIViewController?
    private weak var attachedWindowScene: UIWindowScene?
    private weak var hoverRecognizer: UIHoverGestureRecognizer?
    private weak var continuousScrollRecognizer: UIPanGestureRecognizer?
    private weak var discreteScrollRecognizer: UIPanGestureRecognizer?
    private weak var pinchRecognizer: UIPinchGestureRecognizer?
    private var pointerRecognizer: IndirectPointerGestureRecognizer?
    private var pointerInteraction: UIPointerInteraction?
    private var cursorHidden = false
    private var pointerLockRequested = false
    private var isPointerLocked = false
    private var lockedButtons: UInt8 = 0
    private var isMonitoringKeyboard = false
    private var isMonitoringMouse = false
    private var isAppActive = true
    private var lastContinuousScroll = CGPoint.zero
    private var lastDiscreteScroll = CGPoint.zero
    private var lastPinchScale: CGFloat = 1.0
    private var lastModifiers: UInt8 = 0
    private var observers: [NSObjectProtocol] = []
    private var pointerLockInstalled = false
    private var observedIndirectPointer = false
    private var reportedHardwareInput: Bool?

    private var effectivePrefersPointerLocked: Bool {
        pointerLockRequested
            && isAppActive
            && !hasModalPresented
            && (!GCMouse.mice().isEmpty || GCMouse.current != nil)
    }

    private var hasModalPresented: Bool {
        guard let root = SceneDelegate.shared?.window?.rootViewController else {
            return false
        }
        return root.presentedViewController != nil
    }

    /// Probe attached hardware keyboard / mouse before Rust creates `Game` so
    /// iPad Pro with Magic Keyboard starts straight in classic desktop HUD mode.
    func detectInitialHardwareInput() {
        updateHardwareInputPresence(force: true)
    }

    private func updateHardwareInputPresence(force: Bool = false) {
        let present =
            GCKeyboard.coalesced != nil
            || !GCMouse.mice().isEmpty
            || observedIndirectPointer
        if force || reportedHardwareInput != present {
            reportedHardwareInput = present
            rera21_ios_set_hardware_input_present(present)
        }
    }

    private func markIndirectPointerObserved() {
        if !observedIndirectPointer {
            observedIndirectPointer = true
            updateHardwareInputPresence()
        }
    }

    private func clearObservedIndirectPointerIfDisconnected() {
        if GCKeyboard.coalesced == nil && GCMouse.mice().isEmpty && GCMouse.current == nil {
            observedIndirectPointer = false
        }
    }

    private func emitModifiersIfChanged(_ bits: UInt8) {
        if bits != lastModifiers {
            lastModifiers = bits
            rera21_ios_modifiers(bits)
        }
    }

    private func syncFallbackModifiers(_ flags: UIKeyModifierFlags) {
        if GCKeyboard.coalesced == nil {
            emitModifiersIfChanged(modifierBits(from: flags))
        }
    }

    func setAppActive(_ active: Bool) {
        isAppActive = active
        updatePointerLockPreference()
    }

    /// Prevent indirect trackpad/mouse touches from leaking into `WinitView`'s
    /// raw `WindowEvent::Touch` handler (winit 0.30.13 does not filter `UITouch.type`).
    func installIndirectTouchFilter(on view: UIView) {
        guard let cls = object_getClass(view) else { return }
        let classID = ObjectIdentifier(cls)
        guard !Self.filteredTouchClasses.contains(classID) else { return }
        Self.filteredTouchClasses.insert(classID)

        let selectors: [Selector] = [
            #selector(UIResponder.touchesBegan(_:with:)),
            #selector(UIResponder.touchesMoved(_:with:)),
            #selector(UIResponder.touchesEnded(_:with:)),
            #selector(UIResponder.touchesCancelled(_:with:)),
        ]
        typealias TouchIMP = @convention(c) (AnyObject, Selector, NSSet, UIEvent?) -> Void
        for selector in selectors {
            guard let method = class_getInstanceMethod(cls, selector) else { continue }
            let originalIMP = method_getImplementation(method)
            let originalFn = unsafeBitCast(originalIMP, to: TouchIMP.self)
            let block: @convention(block) (AnyObject, NSSet, UIEvent?) -> Void = {
                target, touches, event in
                let filtered = NSMutableSet()
                for obj in touches {
                    if let touch = obj as? UITouch,
                       touch.type != .indirectPointer,
                       touch.type != .indirect
                    {
                        filtered.add(touch)
                    }
                }
                if filtered.count > 0 {
                    originalFn(target, selector, filtered, event)
                }
            }
            let newIMP = imp_implementationWithBlock(block)
            method_setImplementation(method, newIMP)
        }
    }

    func install(
        on view: UIView,
        viewController: UIViewController?,
        windowScene: UIWindowScene?
    ) {
        installIndirectTouchFilter(on: view)
        if let windowScene {
            attachedWindowScene = windowScene
        }
        if let viewController {
            attachedViewController = viewController
            if !pointerLockInstalled {
                installPointerLockOverride(on: viewController)
                pointerLockInstalled = true
            }
        }
        if attachedView === view {
            return
        }
        attachedView = view

        let hover = UIHoverGestureRecognizer(target: self, action: #selector(handleHover(_:)))
        hover.delegate = self
        view.addGestureRecognizer(hover)
        hoverRecognizer = hover

        let pointer = IndirectPointerGestureRecognizer(target: nil, action: nil)
        pointer.delegate = self
        pointer.isPointerLocked = { [weak self] in
            self?.isPointerLocked ?? false
        }
        pointer.onSyncModifiers = { [weak self] flags in
            self?.markIndirectPointerObserved()
            self?.syncFallbackModifiers(flags)
        }
        pointer.onPointerPress = { [weak self] in
            guard let self else { return }
            if self.effectivePrefersPointerLocked && !self.isPointerLocked {
                self.attachedViewController?.setNeedsUpdateOfPrefersPointerLocked()
            }
        }
        view.addGestureRecognizer(pointer)
        pointerRecognizer = pointer

        let continuousScroll = UIPanGestureRecognizer(
            target: self,
            action: #selector(handleContinuousScroll(_:))
        )
        continuousScroll.allowedScrollTypesMask = .continuous
        continuousScroll.allowedTouchTypes = []
        continuousScroll.delaysTouchesBegan = false
        continuousScroll.cancelsTouchesInView = false
        continuousScroll.delegate = self
        view.addGestureRecognizer(continuousScroll)
        continuousScrollRecognizer = continuousScroll

        let discreteScroll = UIPanGestureRecognizer(
            target: self,
            action: #selector(handleDiscreteScroll(_:))
        )
        discreteScroll.allowedScrollTypesMask = .discrete
        discreteScroll.allowedTouchTypes = []
        discreteScroll.delaysTouchesBegan = false
        discreteScroll.cancelsTouchesInView = false
        discreteScroll.delegate = self
        view.addGestureRecognizer(discreteScroll)
        discreteScrollRecognizer = discreteScroll

        let pinch = UIPinchGestureRecognizer(target: self, action: #selector(handleTrackpadPinch(_:)))
        pinch.allowedTouchTypes = [
            NSNumber(value: UITouch.TouchType.indirect.rawValue),
            NSNumber(value: UITouch.TouchType.indirectPointer.rawValue),
        ]
        pinch.delaysTouchesBegan = false
        pinch.cancelsTouchesInView = false
        pinch.delegate = self
        view.addGestureRecognizer(pinch)
        pinchRecognizer = pinch

        let interaction = UIPointerInteraction(delegate: self)
        view.addInteraction(interaction)
        pointerInteraction = interaction
    }

    private func installPointerLockOverride(on viewController: UIViewController) {
        guard let cls = object_getClass(viewController) else { return }
        let selector = #selector(getter: UIViewController.prefersPointerLocked)
        let block: @convention(block) (AnyObject) -> Bool = { [weak self] _ in
            self?.effectivePrefersPointerLocked ?? false
        }
        let imp = imp_implementationWithBlock(block)
        if !class_addMethod(cls, selector, imp, "B@:"),
           let existing = class_getInstanceMethod(cls, selector)
        {
            method_setImplementation(existing, imp)
        }
    }

    func updateSystemGesturePreferences() {
        let apply: () -> Void = { [weak self] in
            guard let vc = self?.attachedViewController else { return }
            vc.setNeedsUpdateOfScreenEdgesDeferringSystemGestures()
            vc.setNeedsUpdateOfHomeIndicatorAutoHidden()
            vc.setNeedsUpdateOfPrefersPointerLocked()
        }
        if Thread.isMainThread {
            apply()
        } else {
            DispatchQueue.main.async(execute: apply)
        }
    }

    func updatePointerLockPreference() {
        let apply: () -> Void = { [weak self] in
            self?.attachedViewController?.setNeedsUpdateOfPrefersPointerLocked()
        }
        if Thread.isMainThread {
            apply()
        } else {
            DispatchQueue.main.async(execute: apply)
        }
    }

    fileprivate func setPointerLockRequested(_ requested: Bool) {
        guard pointerLockRequested != requested else { return }
        pointerLockRequested = requested
        updatePointerLockPreference()
        pointerInteraction?.invalidate()
    }

    private func releaseLockedButtons() {
        for button: UInt8 in 0..<5 {
            let bit = UInt8(1 << button)
            if lockedButtons & bit != 0 {
                lockedButtons &= ~bit
                rera21_ios_mouse_button(button, false)
            }
        }
    }

    func startMouseMonitoring() {
        if isMonitoringMouse {
            for mouse in GCMouse.mice() {
                bind(mouse: mouse)
            }
            if let current = GCMouse.current {
                bind(mouse: current)
            }
            return
        }
        isMonitoringMouse = true
        let center = NotificationCenter.default
        let connect = center.addObserver(
            forName: .GCMouseDidConnect,
            object: nil,
            queue: .main
        ) { [weak self] note in
            if let mouse = note.object as? GCMouse {
                self?.bind(mouse: mouse)
            }
            self?.updateHardwareInputPresence()
            self?.updatePointerLockPreference()
        }
        let becameCurrent = center.addObserver(
            forName: .GCMouseDidBecomeCurrent,
            object: nil,
            queue: .main
        ) { [weak self] note in
            if let mouse = note.object as? GCMouse {
                self?.bind(mouse: mouse)
            }
            self?.updateHardwareInputPresence()
            self?.updatePointerLockPreference()
        }
        let disconnect = center.addObserver(
            forName: .GCMouseDidDisconnect,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            guard let self else { return }
            self.releaseLockedButtons()
            self.clearObservedIndirectPointerIfDisconnected()
            self.updateHardwareInputPresence()
            self.updatePointerLockPreference()
        }
        let lockChanged = center.addObserver(
            forName: UIPointerLockState.didChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] note in
            guard let self else { return }
            if let scene = note.userInfo?[UIPointerLockState.sceneUserInfoKey] as? UIWindowScene {
                if let attached = self.attachedWindowScene, scene !== attached {
                    return
                }
                self.setPointerLocked(scene.pointerLockState?.isLocked ?? false)
            } else {
                self.setPointerLocked(self.attachedWindowScene?.pointerLockState?.isLocked ?? false)
            }
        }
        observers.append(contentsOf: [connect, becameCurrent, disconnect, lockChanged])
        for mouse in GCMouse.mice() {
            bind(mouse: mouse)
        }
        if let current = GCMouse.current {
            bind(mouse: current)
        }
        if let locked = attachedWindowScene?.pointerLockState?.isLocked {
            setPointerLocked(locked)
        }
    }

    private func setPointerLocked(_ locked: Bool) {
        guard isPointerLocked != locked else { return }
        isPointerLocked = locked
        if locked {
            pointerRecognizer?.forceRelease()
            lastContinuousScroll = .zero
            lastDiscreteScroll = .zero
        } else {
            releaseLockedButtons()
            if !cursorHidden || !isAppActive || hasModalPresented {
                rera21_ios_cursor_left()
            }
        }
        pointerInteraction?.invalidate()
        NSLog(
            "RERA21 pointerLock: locked=\(locked) requested=\(pointerLockRequested) mice=\(GCMouse.mice().count)"
        )
        rera21_ios_pointer_lock_changed(locked)
    }

    private func bind(mouse: GCMouse) {
        mouse.handlerQueue = .main
        guard let mouseInput = mouse.mouseInput else { return }
        mouseInput.mouseMovedHandler = { [weak self] _, deltaX, deltaY in
            guard let self, self.isPointerLocked, self.isAppActive, !self.hasModalPresented else {
                return
            }
            // GCMouse reports Y-up; UIKit and the canvas use Y-down.
            rera21_ios_pointer_delta(Double(deltaX), Double(-deltaY))
        }
        let bindButton: (GCDeviceButtonInput?, UInt8) -> Void = { [weak self] button, index in
            button?.pressedChangedHandler = { [weak self] _, _, pressed in
                guard let self, self.isPointerLocked, self.isAppActive, !self.hasModalPresented else {
                    return
                }
                let bit = UInt8(1 << index)
                let wasPressed = (self.lockedButtons & bit) != 0
                guard wasPressed != pressed else { return }
                if pressed {
                    self.lockedButtons |= bit
                } else {
                    self.lockedButtons &= ~bit
                }
                rera21_ios_mouse_button(index, pressed)
            }
        }
        bindButton(mouseInput.leftButton, 0)
        bindButton(mouseInput.rightButton, 1)
        bindButton(mouseInput.middleButton, 2)
        if let aux = mouseInput.auxiliaryButtons {
            if aux.count > 0 { bindButton(aux[0], 3) }
            if aux.count > 1 { bindButton(aux[1], 4) }
        }
        mouseInput.scroll.valueChangedHandler = { [weak self] _, xValue, yValue in
            guard let self, self.isPointerLocked, self.isAppActive, !self.hasModalPresented else {
                return
            }
            let dx = Double(xValue) * 12.0
            // GCMouse scroll is Y-up; UIKit scroll deltas are Y-down.
            let dy = Double(-yValue) * 12.0
            if dx != 0 || dy != 0 {
                rera21_ios_scroll(dx, dy, true)
            }
        }
    }

    func startKeyboardMonitoring() {
        if isMonitoringKeyboard {
            if let keyboard = GCKeyboard.coalesced {
                bind(keyboard: keyboard)
            }
            return
        }
        isMonitoringKeyboard = true
        let center = NotificationCenter.default
        let connect = center.addObserver(
            forName: .GCKeyboardDidConnect,
            object: nil,
            queue: .main
        ) { [weak self] note in
            if let keyboard = note.object as? GCKeyboard {
                self?.bind(keyboard: keyboard)
            }
            self?.updateHardwareInputPresence()
        }
        let disconnect = center.addObserver(
            forName: .GCKeyboardDidDisconnect,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            guard let self else { return }
            self.emitModifiersIfChanged(0)
            self.clearObservedIndirectPointerIfDisconnected()
            self.updateHardwareInputPresence()
        }
        observers.append(contentsOf: [connect, disconnect])
        if let keyboard = GCKeyboard.coalesced {
            bind(keyboard: keyboard)
        }
        updateHardwareInputPresence()
    }

    private func bind(keyboard: GCKeyboard) {
        keyboard.handlerQueue = .main
        keyboard.keyboardInput?.keyChangedHandler = { [weak self] keyboardInput, _, keyCode, pressed in
            guard let self else { return }
            let mods = modifierBits(from: keyboardInput)
            self.emitModifiersIfChanged(mods)
            let usage = UInt32(keyCode.rawValue)
            if (0xE0...0xE7).contains(usage) {
                return
            }
            if pressed && (!self.isAppActive || self.hasModalPresented) {
                return
            }
            rera21_ios_key(usage, pressed)
            if usage == 0x29 && !pressed && self.effectivePrefersPointerLocked && !self.isPointerLocked {
                self.attachedViewController?.setNeedsUpdateOfPrefersPointerLocked()
                self.pointerInteraction?.invalidate()
            }
        }
    }

    func handlePressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) -> Bool {
        let isEditing = attachedView?.isFirstResponder == true
        let modal = hasModalPresented
        let modFlags = event?.modifierFlags ?? []
        if isEditing || modal {
            if !modal && GCKeyboard.coalesced == nil {
                emitModifiersIfChanged(modifierBits(from: modFlags))
                for press in presses {
                    if let key = press.key {
                        let usage = UInt32(key.keyCode.rawValue)
                        if !(0xE0...0xE7).contains(usage) {
                            rera21_ios_key(usage, true)
                        }
                    }
                }
            }
            return false
        }
        if presses.contains(where: { ($0.key?.modifierFlags ?? modFlags).contains(.command) }) {
            let isCmdG = presses.allSatisfy { press in
                guard let key = press.key else { return false }
                return key.keyCode.rawValue == 0x0A && key.modifierFlags.contains(.command)
            }
            if !isCmdG {
                return false
            }
        }
        if GCKeyboard.coalesced == nil {
            emitModifiersIfChanged(modifierBits(from: modFlags))
            for press in presses {
                if let key = press.key {
                    let usage = UInt32(key.keyCode.rawValue)
                    if !(0xE0...0xE7).contains(usage) {
                        rera21_ios_key(usage, true)
                    }
                }
            }
        }
        return true
    }

    func handlePressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) -> Bool {
        let isEditing = attachedView?.isFirstResponder == true
        let modal = hasModalPresented
        let modFlags = event?.modifierFlags ?? []
        if isEditing || modal {
            if !modal && GCKeyboard.coalesced == nil {
                emitModifiersIfChanged(modifierBits(from: modFlags))
                for press in presses {
                    if let key = press.key {
                        let usage = UInt32(key.keyCode.rawValue)
                        if !(0xE0...0xE7).contains(usage) {
                            rera21_ios_key(usage, false)
                        }
                    }
                }
            }
            return false
        }
        if presses.contains(where: { ($0.key?.modifierFlags ?? modFlags).contains(.command) }) {
            let isCmdG = presses.allSatisfy { press in
                guard let key = press.key else { return false }
                return key.keyCode.rawValue == 0x0A && key.modifierFlags.contains(.command)
            }
            if !isCmdG {
                return false
            }
        }
        if GCKeyboard.coalesced == nil {
            emitModifiersIfChanged(modifierBits(from: modFlags))
            for press in presses {
                if let key = press.key {
                    let usage = UInt32(key.keyCode.rawValue)
                    if !(0xE0...0xE7).contains(usage) {
                        rera21_ios_key(usage, false)
                        if usage == 0x29 && effectivePrefersPointerLocked && !isPointerLocked {
                            attachedViewController?.setNeedsUpdateOfPrefersPointerLocked()
                            pointerInteraction?.invalidate()
                        }
                    }
                }
            }
        }
        return true
    }

    func handlePressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) -> Bool {
        handlePressesEnded(presses, with: event)
    }

    func resetTransientState() {
        pointerRecognizer?.forceRelease()
        releaseLockedButtons()
        if isPointerLocked {
            setPointerLocked(false)
        } else {
            rera21_ios_cursor_left()
        }
        updatePointerLockPreference()
        emitModifiersIfChanged(0)
        lastContinuousScroll = .zero
        lastDiscreteScroll = .zero
        lastPinchScale = 1.0
    }

    fileprivate func setCursorHidden(_ hidden: Bool) {
        guard cursorHidden != hidden else { return }
        cursorHidden = hidden
        pointerInteraction?.invalidate()
    }

    @objc private func handleHover(_ recognizer: UIHoverGestureRecognizer) {
        let lockedNow = isPointerLocked || (attachedWindowScene?.pointerLockState?.isLocked == true)
        if lockedNow {
            return
        }
        guard let view = attachedView else { return }
        let location = recognizer.location(in: view)
        switch recognizer.state {
        case .began:
            markIndirectPointerObserved()
            syncFallbackModifiers(recognizer.modifierFlags)
            if cursorHidden || effectivePrefersPointerLocked {
                pointerInteraction?.invalidate()
            }
            let (x, y) = physicalPoint(of: location, in: view)
            rera21_ios_cursor_moved(x, y)
        case .changed:
            markIndirectPointerObserved()
            syncFallbackModifiers(recognizer.modifierFlags)
            let (x, y) = physicalPoint(of: location, in: view)
            rera21_ios_cursor_moved(x, y)
        case .ended, .cancelled:
            let hasActiveButton = (pointerRecognizer?.activeButtons ?? 0) != 0
            guard !hasActiveButton else { return }
            if effectivePrefersPointerLocked
                && (recognizer.state == .cancelled
                    || view.bounds.insetBy(dx: 12, dy: 12).contains(location))
            {
                return
            }
            rera21_ios_cursor_left()
        default:
            break
        }
    }

    @objc private func handleContinuousScroll(_ recognizer: UIPanGestureRecognizer) {
        guard !isPointerLocked else { return }
        guard let view = attachedView else { return }
        let translation = recognizer.translation(in: view)
        switch recognizer.state {
        case .began:
            markIndirectPointerObserved()
            syncFallbackModifiers(recognizer.modifierFlags)
            let (x, y) = physicalPoint(of: recognizer.location(in: view), in: view)
            rera21_ios_cursor_moved(x, y)
            lastContinuousScroll = translation
        case .changed:
            let dx = Double(translation.x - lastContinuousScroll.x)
            let dy = Double(translation.y - lastContinuousScroll.y)
            lastContinuousScroll = translation
            if dx != 0 || dy != 0 {
                rera21_ios_scroll(dx, dy, true)
            }
        case .ended, .cancelled, .failed:
            lastContinuousScroll = .zero
        default:
            break
        }
    }

    @objc private func handleDiscreteScroll(_ recognizer: UIPanGestureRecognizer) {
        guard !isPointerLocked else { return }
        guard let view = attachedView else { return }
        let translation = recognizer.translation(in: view)
        switch recognizer.state {
        case .began:
            syncFallbackModifiers(recognizer.modifierFlags)
            let (x, y) = physicalPoint(of: recognizer.location(in: view), in: view)
            rera21_ios_cursor_moved(x, y)
            lastDiscreteScroll = translation
        case .changed:
            let dx = Double(translation.x - lastDiscreteScroll.x)
            let dy = Double(translation.y - lastDiscreteScroll.y)
            lastDiscreteScroll = translation
            if dx != 0 || dy != 0 {
                rera21_ios_scroll(dx, dy, false)
            }
        case .ended, .cancelled, .failed:
            lastDiscreteScroll = .zero
        default:
            break
        }
    }

    @objc private func handleTrackpadPinch(_ recognizer: UIPinchGestureRecognizer) {
        guard let view = attachedView else { return }
        switch recognizer.state {
        case .began:
            syncFallbackModifiers(recognizer.modifierFlags)
            lastPinchScale = recognizer.scale
        case .changed:
            let current = recognizer.scale
            let previous = lastPinchScale
            lastPinchScale = current
            if previous > 0 && current > 0 {
                let ratio = Double(current / previous)
                let (x, y) = physicalPoint(of: recognizer.location(in: view), in: view)
                rera21_ios_pinch_zoom(ratio, x, y)
            }
        case .ended, .cancelled, .failed:
            lastPinchScale = 1.0
        default:
            break
        }
    }

    func gestureRecognizer(
        _ gestureRecognizer: UIGestureRecognizer,
        shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer
    ) -> Bool {
        if let hover = hoverRecognizer,
           gestureRecognizer === hover || otherGestureRecognizer === hover
        {
            return true
        }
        let isScrollOrPinch: (UIGestureRecognizer) -> Bool = { [weak self] r in
            guard let self else { return false }
            return r === self.continuousScrollRecognizer
                || r === self.discreteScrollRecognizer
                || r === self.pinchRecognizer
        }
        return isScrollOrPinch(gestureRecognizer) && isScrollOrPinch(otherGestureRecognizer)
    }

    func pointerInteraction(
        _ interaction: UIPointerInteraction,
        regionFor request: UIPointerRegionRequest,
        defaultRegion: UIPointerRegion
    ) -> UIPointerRegion? {
        guard let view = interaction.view else { return defaultRegion }
        return UIPointerRegion(rect: view.bounds, identifier: "rera21.canvas" as NSString)
    }

    func pointerInteraction(
        _ interaction: UIPointerInteraction,
        styleFor region: UIPointerRegion
    ) -> UIPointerStyle? {
        (cursorHidden || isPointerLocked || effectivePrefersPointerLocked)
            ? UIPointerStyle.hidden()
            : nil
    }
}

@_cdecl("rera21_ios_exit_app")
public func rera21_ios_exit_app() {
    let apply: () -> Void = {
        IPadInputController.shared.setAppActive(false)
        IPadInputController.shared.resetTransientState()
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) {
            Darwin.exit(0)
        }
    }
    if Thread.isMainThread {
        apply()
    } else {
        DispatchQueue.main.async(execute: apply)
    }
}

@_cdecl("rera21_ios_set_cursor_hidden")
public func rera21_ios_set_cursor_hidden(_ hidden: Bool) {
    let apply = {
        IPadInputController.shared.setCursorHidden(hidden)
    }
    if Thread.isMainThread {
        apply()
    } else {
        DispatchQueue.main.async(execute: apply)
    }
}

@_cdecl("rera21_ios_set_pointer_lock")
public func rera21_ios_set_pointer_lock(_ locked: Bool) {
    let apply = {
        IPadInputController.shared.setPointerLockRequested(locked)
    }
    if Thread.isMainThread {
        apply()
    } else {
        DispatchQueue.main.async(execute: apply)
    }
}
