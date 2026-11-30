import UIKit

// Register native iOS orientation handler for the Portrait / Landscape toggle.
sls_register_ios_orientation_callback { isLandscape in
    DispatchQueue.main.async {
        let mask: UIInterfaceOrientationMask = (isLandscape != 0) ? .landscape : .portrait
        if #available(iOS 16.0, *) {
            if let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene {
                let prefs = UIWindowScene.GeometryPreferences.iOS(interfaceOrientations: mask)
                scene.requestGeometryUpdate(prefs, errorHandler: nil)
            }
        } else {
            let value = (isLandscape != 0)
                ? UIInterfaceOrientation.landscapeRight.rawValue
                : UIInterfaceOrientation.portrait.rawValue
            UIDevice.current.setValue(value, forKey: "orientation")
        }
    }
}

// Hand control directly to Rust (eframe/winit), which owns UIApplicationMain on iOS.
sls_ios_main()
