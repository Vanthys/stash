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
