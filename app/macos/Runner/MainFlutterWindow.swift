import Cocoa
import FlutterMacOS

class MainFlutterWindow: NSWindow {
  private var windowChrome: WindowChrome?

  override func awakeFromNib() {
    let flutterViewController = FlutterViewController()
    let windowFrame = self.frame
    self.contentViewController = flutterViewController
    self.setFrame(windowFrame, display: true)

    RegisterGeneratedPlugins(registry: flutterViewController)
    registerAppIcon(messenger: flutterViewController.engine.binaryMessenger)
    windowChrome = WindowChrome(
      window: self, messenger: flutterViewController.engine.binaryMessenger)

    super.awakeFromNib()
  }

  func show() {
    windowChrome?.show()
  }

  // The red button and the app-drawn close both end here. While stash runs
  // in the tray, closing only hides the window.
  override func close() {
    guard let windowChrome, windowChrome.hideOnClose else {
      super.close()
      return
    }
    orderOut(nil)
    windowChrome.sendState()
  }

  // A drag only starts from the press that began it, and the channel call
  // arrives after that press has been handled.
  override func sendEvent(_ event: NSEvent) {
    if event.type == .leftMouseDown {
      windowChrome?.lastMouseDown = event
    }
    super.sendEvent(event)
  }

  // Switches the Dock icon over `stash/app_icon` (see
  // lib/src/core/services/app_icon.dart) to PNG data Dart drew on Apple's
  // grid, pre-made colours included. The bundle's own icon is fixed at build
  // time, so the Dock shows the default again while the app is closed.
  private func registerAppIcon(messenger: FlutterBinaryMessenger) {
    let channel = FlutterMethodChannel(name: "stash/app_icon", binaryMessenger: messenger)
    channel.setMethodCallHandler { call, result in
      guard call.method == "setIconImage" else {
        result(FlutterMethodNotImplemented)
        return
      }
      guard let args = call.arguments as? [String: Any],
        let data = args["data"] as? FlutterStandardTypedData,
        let image = NSImage(data: data.data)
      else {
        result(FlutterError(code: "bad_args", message: "Expected PNG data", details: nil))
        return
      }
      NSApp.applicationIconImage = image
      result(nil)
    }
  }
}

// The app-drawn title bar over `stash/window` (see
// lib/src/core/services/window_chrome.dart). The content extends under a
// transparent title bar, and the traffic lights stay native, moved to sit
// centred in the app bar. AppKit keeps the resize edges. Also shows and hides
// the window for the tray.
fileprivate class WindowChrome {
  // The desktop toolbarHeight in lib/src/core/theme.dart.
  private static let titleBarHeight: CGFloat = 48
  // As in windows with a unified toolbar.
  private static let buttonsLeft: CGFloat = 20
  private static let buttonTypes: [NSWindow.ButtonType] = [
    .closeButton, .miniaturizeButton, .zoomButton,
  ]
  // The setting's key in shared_preferences, which keeps it in the user defaults.
  private static let enabledKey = "flutter.stash.custom_title_bar"

  private unowned let window: NSWindow
  private let channel: FlutterMethodChannel
  private var customFrame = false
  // AppKit's own layout, put back when the custom frame turns off.
  private var defaultHeight: CGFloat?
  private var defaultOrigins: [NSPoint] = []
  private var observedViews: [NSView] = []
  private var frameObservers: [NSObjectProtocol] = []
  private var isLayingOut = false
  var lastMouseDown: NSEvent?
  // Closing hides the window instead, while stash runs in the tray.
  var hideOnClose = false

  init(window: NSWindow, messenger: FlutterBinaryMessenger) {
    self.window = window
    channel = FlutterMethodChannel(name: "stash/window", binaryMessenger: messenger)
    channel.setMethodCallHandler { [weak self] call, result in
      self?.handle(call, result: result)
    }
    let center = NotificationCenter.default
    for name in [
      NSWindow.didResizeNotification, NSWindow.didExitFullScreenNotification,
      NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification,
      // Also when the window first shows or is hidden, for `visible`.
      NSWindow.didChangeOcclusionStateNotification,
    ] {
      center.addObserver(forName: name, object: window, queue: .main) { [weak self] _ in
        self?.layoutButtons()
        self?.sendState()
      }
    }
    center.addObserver(
      forName: NSWindow.willEnterFullScreenNotification, object: window, queue: .main
    ) { [weak self] _ in
      self?.sendState(fullscreen: true)
    }
    // Before the window first shows, so it doesn't open with the system title bar.
    setCustomFrame(UserDefaults.standard.object(forKey: Self.enabledKey) as? Bool ?? true)
  }

  private var buttons: [NSButton] {
    Self.buttonTypes.compactMap { window.standardWindowButton($0) }
  }

  private func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    switch call.method {
    case "getInfo":
      var info = state()
      info["supported"] = true
      info["resizeEdges"] = [String]()
      info["buttonLayout"] = ""
      info["systemButtonsWidth"] = systemButtonsWidth()
      result(info)
    case "setCustomFrame":
      setCustomFrame(call.arguments as? Bool ?? false)
      result(nil)
    case "startDrag":
      // Not once the button is up: AppKit warns about a move that ends before it begins.
      if let event = lastMouseDown, NSEvent.pressedMouseButtons & 1 != 0 {
        window.performDrag(with: event)
      }
      result(nil)
    case "minimize":
      window.miniaturize(nil)
      result(nil)
    case "toggleMaximize":
      // Only a double-click on the title bar gets here, since the buttons are
      // AppKit's, so it does what the system setting says.
      switch UserDefaults.standard.string(forKey: "AppleActionOnDoubleClick") {
      case "Minimize": window.miniaturize(nil)
      case "None": break
      default: window.zoom(nil)
      }
      result(nil)
    case "close":
      window.performClose(nil)
      result(nil)
    case "showWindowMenu":
      // macOS has no window menu.
      result(nil)
    case "setHideOnClose":
      hideOnClose = call.arguments as? Bool ?? false
      result(nil)
    case "show":
      show()
      result(nil)
    case "toggle":
      // Only from code: a click on a menu bar icon opens its menu.
      if window.isVisible && !window.isMiniaturized && NSApp.isActive {
        window.orderOut(nil)
        sendState()
      } else {
        show()
      }
      result(nil)
    case "hide":
      window.orderOut(nil)
      sendState()
      result(nil)
    case "quit":
      NSApp.terminate(nil)
      result(nil)
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private func state(fullscreen: Bool? = nil) -> [String: Any] {
    [
      "maximized": window.isZoomed,
      "fullscreen": fullscreen ?? window.styleMask.contains(.fullScreen),
      "focused": window.isKeyWindow,
      "visible": window.isVisible,
    ]
  }

  func show() {
    NSApp.activate(ignoringOtherApps: true)
    window.makeKeyAndOrderFront(nil)
    sendState()
  }

  func sendState(fullscreen: Bool? = nil) {
    channel.invokeMethod("stateChanged", arguments: state(fullscreen: fullscreen))
  }

  // From the left edge to past the zoom button. The title adds its own spacing.
  private func systemButtonsWidth() -> CGFloat {
    let buttons = self.buttons
    guard let first = buttons.first, let last = buttons.last else { return 0 }
    return Self.buttonsLeft + last.frame.maxX - first.frame.minX
  }

  private func setCustomFrame(_ on: Bool) {
    customFrame = on
    if on {
      window.styleMask.insert(.fullSizeContentView)
    } else {
      window.styleMask.remove(.fullSizeContentView)
    }
    window.titlebarAppearsTransparent = on
    window.titleVisibility = on ? .hidden : .visible
    layoutButtons()
  }

  // AppKit lays the title bar out again on its own schedule (style changes,
  // resizes, fullscreen, focus), putting the buttons back, so they're moved
  // again after each.
  private func observeFrames(of views: [NSView]) {
    guard views != observedViews else { return }
    let center = NotificationCenter.default
    frameObservers.forEach { center.removeObserver($0) }
    observedViews = views
    frameObservers = views.map { view in
      view.postsFrameChangedNotifications = true
      return center.addObserver(
        forName: NSView.frameDidChangeNotification, object: view, queue: .main
      ) { [weak self] _ in
        self?.layoutButtons()
      }
    }
  }

  private func layoutButtons() {
    let buttons = self.buttons
    guard !isLayingOut, let first = buttons.first,
      let container = first.superview?.superview,
      !window.styleMask.contains(.fullScreen)
    else { return }
    // Setting the frames below posts frame changes too.
    isLayingOut = true
    defer { isLayingOut = false }
    observeFrames(of: [container] + buttons)
    // The first time round, before anything has moved, once AppKit has laid it out.
    if defaultHeight == nil {
      guard container.frame.height > 0, first.frame.minX > 0 else { return }
      defaultHeight = container.frame.height
      defaultOrigins = buttons.map { $0.frame.origin }
    }
    guard let defaultHeight, buttons.count == defaultOrigins.count else { return }
    let height = customFrame ? Self.titleBarHeight : defaultHeight
    var frame = container.frame
    frame.size.height = height
    frame.origin.y = window.frame.height - height
    container.frame = frame
    let shift = customFrame ? Self.buttonsLeft - defaultOrigins[0].x : 0
    for (button, origin) in zip(buttons, defaultOrigins) {
      let y = customFrame ? (height - button.frame.height) / 2 : origin.y
      button.setFrameOrigin(NSPoint(x: origin.x + shift, y: y))
    }
  }
}
