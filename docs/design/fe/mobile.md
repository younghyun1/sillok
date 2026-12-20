# Native clients

Both clients call the same [native core](../../../crates/mobile/src/lib.rs) through UniFFI. A local profile owns an encrypted database and its device key. Web sign-in pairs a relay account independently of local unlock. Use [synthetic data](../../architecture/be/security.md) for current builds. Keep the recovery kit separate. The Android and iOS builds below use development profiles.

## Screen behavior

- **Today** puts capture and the next actionable occurrence first. The timeline opens as a sheet on a phone and can sit beside the list on a tablet. Dates in the UI follow the system locale. Numeric civil dates crossing the bridge use the Gregorian calendar.
- **Lists** groups filters, saved views, parent selection, trash and bulk actions. Preserve the archive, item and observed version together. A stale edit can be compared with the latest revision before saving.
- **History** defaults to By day. Use All items for the full task browser. An activity detail should identify the actor, time and item even if the current title has changed.
- **Insights** provides the day grid and an accessible detail path. Tap a date to return to its activity. Partial results must identify the limit.
- **Feedback** keeps Undo available with an explicit dismissal control. [Android](../../../platform/android/app/src/main/kotlin/dev/cyh/sillok/Root.kt) gives reversible changes the longer Material snackbar timeout. [iOS](../../../platform/ios/Sillok/Root.swift) uses eight seconds and keeps a reversible confirmation until action, dismissal or replacement when [assistive technology](https://developer.apple.com/documentation/swiftui/environmentvalues/accessibilityenabled) is active.

## Android 17

Use JDK 21, Gradle 9.9.4, the Android SDK 37.2 platform and NDK 30.0.16248370. Set `ANDROID_HOME` to the SDK. The [packager](../../../crates/pack/src/android.rs) uses its versioned NDK path or `ANDROID_NDK_HOME`. Run from the repository root with the nightly toolchain and `rust-src`. Regenerate bindings and both ABI libraries after Rust changes.

```bash
cargo run --locked -p sillok-pack -- android
gradle -p platform/android :app:assembleStandaloneDebug :app:assembleFcmDebug :app:assembleStandaloneDebugAndroidTest :app:lintStandaloneDebug :app:lintFcmDebug
```

The [application](../../../platform/android/app/build.gradle.kts) requires API 37 and targets API 37. Packaged ABIs are arm64-v8a and x86_64. Standalone omits Firebase. The FCM variant reads the public Gradle properties `FIREBASE_PROJECT`, `FIREBASE_APP`, `FIREBASE_SENDER` and `FIREBASE_API_KEY`. Keep service credentials on the relay.

Use an **isolated emulator** with the chosen serial in `ANDROID_SERIAL`. Installing with `-r` replaces the matching preview application and preserves its stored data. Instrumentation stops a running instance. The [four instrumented tests](../../../platform/android/app/src/androidTest/kotlin/dev/cyh/sillok/NativeTests.kt) use temporary profiles and unique Keystore aliases. They check key storage and malformed envelopes, encrypted backup and recovery, conflict review and reminder handles across mute and reactivation. They never submit a notification.

```bash
apk=platform/android/app/build/outputs/apk
adb -s "$ANDROID_SERIAL" shell getprop ro.build.version.sdk
adb -s "$ANDROID_SERIAL" shell getconf PAGE_SIZE
adb -s "$ANDROID_SERIAL" install -r "$apk/standalone/debug/app-standalone-debug.apk"
adb -s "$ANDROID_SERIAL" install -r -t "$apk/androidTest/standalone/debug/app-standalone-debug-androidTest.apk"
adb -s "$ANDROID_SERIAL" shell am instrument -w -e class dev.cyh.sillok.NativeTests dev.cyh.sillok.test/androidx.test.runner.AndroidJUnitRunner
adb -s "$ANDROID_SERIAL" shell am start -W -n dev.cyh.sillok/.MainActivity
```

Expect `OK (4 tests)` in the instrumentation output. An API 37 x86_64 emulator with 16,384-byte pages passed this run. The application sets the secure-window flag. Inspect content using the accessible labels on the test device.

## Swift and iOS

On Linux or macOS with a Swift toolchain, run `cargo run --locked -p sillok-pack -- test-swift`. This command regenerates the host bindings, stages [a local Swift package](../../../platform/ios/Bridge/Package.swift) and runs [the same XCTest cases](../../../platform/ios/Tests/NativeTests.swift) against the Rust library, including recovery, stale edits, notification reservations, sheet identity and date conversion. The test package contains the portable Swift sources. It does not link SwiftUI, Keychain, AlarmKit or notification delegates.

For a device or simulator build, use Apple Silicon, Xcode with the iOS 26 SDK or newer and XcodeGen 2.49.1 or newer. Run `cargo run --locked -p sillok-pack -- ios` to stage the device and simulator archives, generate Swift bindings and artwork and generate `platform/ios/Sillok.xcodeproj`. Select the Sillok scheme and a dedicated destination. Run the test action before opening a synthetic profile. The [project](../../../platform/ios/project.yml) targets iOS 17 and weak-links AlarmKit. Device testing requires the correct team, application identifier and notification entitlements.

## Delivery checks before distribution

Each platform reserves at most 48 requests across all archives. Test denied permissions, a late wake, a zone change, a silent push after another device completes an item, a cancelled reminder and an explicit lock while a banner is visible. Confirm stale buttons cannot create a second action. Compare the user's calendar day with the recorded time around a repeated hour. Verify the permission explanation and the displayed delivery horizon after each change.

[Android](../../../platform/android/app/src/main/kotlin/dev/cyh/sillok/Alarms.kt) uses inexact delivery by default and tries exact scheduling for a strong alert with permission. [iOS](../../../platform/ios/Sillok/Delivery.swift) uses local notifications and can request [AlarmKit](../../../platform/ios/Sillok/AlarmDelivery.swift) for stronger alerts on supported devices. Exercise channel settings, device focus modes, reboot, battery restrictions, push enrollment, physical key protection and actual delivery on hardware. A reservation accepted by the OS is insufficient evidence that a banner appeared.
