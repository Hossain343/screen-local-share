import UIKit

@main
class AppDelegate: UIResponder, UIApplicationDelegate {
    var window: UIWindow?
    static var orientationLock: UIInterfaceOrientationMask = .portrait

    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
    ) -> Bool {
        sls_register_ios_orientation_callback { isLandscape in
            DispatchQueue.main.async {
                AppDelegate.orientationLock = (isLandscape != 0) ? .landscape : .portrait
                if #available(iOS 16.0, *) {
                    if let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene {
                        let prefs = UIWindowScene.GeometryPreferences.iOS(
                            interfaceOrientations: AppDelegate.orientationLock
                        )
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

        DispatchQueue.main.async {
            sls_ios_main()
        }
        return true
    }

    func application(
        _ application: UIApplication,
        supportedInterfaceOrientationsFor window: UIWindow?
    ) -> UIInterfaceOrientationMask {
        return AppDelegate.orientationLock
    }
}
