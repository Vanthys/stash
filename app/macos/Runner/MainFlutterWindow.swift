import Cocoa
import FlutterMacOS

class MainFlutterWindow: NSWindow {
  override func awakeFromNib() {
    let flutterViewController = FlutterViewController()
    let windowFrame = self.frame
    self.contentViewController = flutterViewController
    self.setFrame(windowFrame, display: true)

    RegisterGeneratedPlugins(registry: flutterViewController)
    registerAppIcon(messenger: flutterViewController.engine.binaryMessenger)

    super.awakeFromNib()
  }

  // Switches the Dock icon over `stash/app_icon` (see
  // lib/src/core/services/app_icon.dart), to a pre-made one or to PNG data
  // Dart drew in the system accent. The bundle's own icon is fixed at build
  // time, so the Dock shows the default again while the app is closed.
  private func registerAppIcon(messenger: FlutterBinaryMessenger) {
    let channel = FlutterMethodChannel(name: "stash/app_icon", binaryMessenger: messenger)
    channel.setMethodCallHandler { call, result in
      if call.method == "setIconImage" {
        // Already drawn on Apple's grid.
        guard let args = call.arguments as? [String: Any],
          let data = args["data"] as? FlutterStandardTypedData,
          let image = NSImage(data: data.data)
        else {
          result(FlutterError(code: "bad_args", message: "Expected PNG data", details: nil))
          return
        }
        NSApp.applicationIconImage = image
        result(nil)
        return
      }
      guard call.method == "setIcon" else {
        result(FlutterMethodNotImplemented)
        return
      }
      guard let name = call.arguments as? String,
        name.allSatisfy({ $0.isLowercase }),
        let image = MainFlutterWindow.appIcon(named: name)
      else {
        result(FlutterError(code: "bad_args", message: "Unknown app icon", details: nil))
        return
      }
      NSApp.applicationIconImage = image
      result(nil)
    }
  }

  // The generated PNG fills 90% of its square; Apple's grid wants 80%.
  private static func appIcon(named name: String) -> NSImage? {
    let key = FlutterDartProject.lookupKey(forAsset: "assets/icon/app/\(name).png")
    guard
      let app = Bundle.main.privateFrameworksURL?.appendingPathComponent("App.framework"),
      let path = Bundle(url: app)?.path(forResource: key, ofType: nil),
      let source = NSImage(contentsOfFile: path)
    else { return nil }
    let size = NSSize(width: 1024, height: 1024)
    let image = NSImage(size: size)
    image.lockFocus()
    source.draw(in: NSRect(origin: .zero, size: size).insetBy(dx: 57, dy: 57))
    image.unlockFocus()
    return image
  }
}
