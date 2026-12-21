# Native clients

Both clients call the same [native core](../../../crates/mobile/src/lib.rs) through UniFFI. A local profile owns an encrypted database and its device key. Web sign-in pairs a relay account independently of local unlock. Use [synthetic data](../../architecture/be/security.md) for current builds. Keep the recovery kit separate. The Android and iOS builds below use development profiles.

## Renderer choice

Keep SwiftUI and Jetpack Compose as the native shells over Rust. [Iced Mobile](https://github.com/iced-mobile) currently develops Android support in a fork. The [upstream mobile issue](https://github.com/iced-rs/iced/issues/302) remains open. A separate [iOS and Android example](https://github.com/Leinnan/iced_mobile) demonstrates feasibility. Revisit a shared renderer when a maintained implementation on both targets passes the same accessibility, text entry, background restoration, notification action and frame pacing checks. The existing UniFFI boundary keeps that experiment independent of storage and synchronization.

## Screen behavior

- **Today** puts capture and the next actionable occurrence first. The timeline opens as a sheet on a phone and can sit beside the list on a tablet. Dates in the UI follow the system locale. Numeric civil dates crossing the bridge use the Gregorian calendar.
- **Lists** groups filters, saved views, parent selection, trash and bulk actions. Preserve the archive, item and observed version together. A stale edit can be compared with the latest revision before saving.
- **History** defaults to By day. Use All items for the full task browser. An activity detail should identify the actor, time and item even if the current title has changed.
- **Insights** displays recent check-ins for each chore, followed by the full calendar and a text list of days. Numbered days run from Monday through Sunday. Move between months or switch to the heatmap for a longer comparison. A date opens the matching timeline with the same archive and item. Back to check-ins restores the original window. Use a single action per overview strip and individual calendar targets of at least [48 dp on Android](https://developer.android.com/develop/ui/compose/accessibility/api-defaults) and [44 pt on iOS](https://developer.apple.com/design/human-interface-guidelines/accessibility).
- **Lists** show page controls for long agendas and day history. Keep the selected size when changing dates. Reset cursors when the query changes. A parent search reads the archive independently of the visible page. Display the existing multiline Notes value as **Body** under the title.
- **Chore setup** ties the title to a familiar cue and lets a person select weekdays or weekends together. Each time has a native picker and a separate remove action where applicable. Changing one reminder keeps other times intact. Goals can have zero reminders.
- **Feedback** keeps Undo available with an explicit dismissal control. [Android](../../../platform/android/app/src/main/kotlin/dev/cyh/sillok/Root.kt) gives reversible changes the longer Material snackbar timeout. [iOS](../../../platform/ios/Sillok/Root.swift) uses eight seconds and keeps a reversible confirmation until action, dismissal or replacement when [assistive technology](https://developer.apple.com/documentation/swiftui/environmentvalues/accessibilityenabled) is active.

## Android 17

Use JDK 21, Gradle 9.9.4, the Android SDK 37.2 platform and NDK 30.0.16248370. Set `ANDROID_HOME` to the SDK. The [packager](../../../crates/pack/src/android.rs) uses its versioned NDK path or `ANDROID_NDK_HOME`. Run from the repository root with the nightly toolchain and `rust-src`. Regenerate bindings and both ABI libraries after Rust changes.

```bash
cargo run --locked -p sillok-pack -- android
gradle -p platform/android :app:assembleStandaloneDebug :app:assembleFcmDebug :app:assembleStandaloneDebugAndroidTest :app:assembleFcmDebugAndroidTest :app:lintStandaloneDebug :app:lintFcmDebug
```

The [application](../../../platform/android/app/build.gradle.kts) requires API 37 and targets API 37. Packaged ABIs are arm64-v8a and x86_64. Standalone omits Firebase. The FCM variant reads the public Gradle properties `FIREBASE_PROJECT`, `FIREBASE_APP`, `FIREBASE_SENDER` and `FIREBASE_API_KEY`. Keep service credentials on the relay.

Use an **isolated emulator** with the chosen serial in `ANDROID_SERIAL`. Installing with `-r` replaces the matching preview application and preserves its stored data. Instrumentation stops a running instance. The [six instrumented tests](../../../platform/android/app/src/androidTest/kotlin/dev/cyh/sillok/NativeTests.kt) use temporary profiles and unique Keystore aliases. They check key storage and malformed envelopes, encrypted backup and recovery, completion and Undo for a chore with multiple times, conflict review, reminder handles across mute and reactivation, and the actual installed manifest for each delivery profile. They never submit a notification.

```bash
apk=platform/android/app/build/outputs/apk
adb -s "$ANDROID_SERIAL" shell getprop ro.build.version.sdk
adb -s "$ANDROID_SERIAL" shell getconf PAGE_SIZE
for flavor in standalone fcm; do
  adb -s "$ANDROID_SERIAL" install -r "$apk/$flavor/debug/app-$flavor-debug.apk" || break
  adb -s "$ANDROID_SERIAL" install -r -t "$apk/androidTest/$flavor/debug/app-$flavor-debug-androidTest.apk" || break
  adb -s "$ANDROID_SERIAL" shell am instrument -w -e class dev.cyh.sillok.NativeTests dev.cyh.sillok.test/androidx.test.runner.AndroidJUnitRunner
done
adb -s "$ANDROID_SERIAL" shell am start -W -n dev.cyh.sillok/.MainActivity
```

Expect `OK (7 tests)` for each flavor. An API 37 x86_64 emulator with 16,384-byte pages passed this run. The application sets the secure-window flag. Inspect content using the accessible labels on the test device.

## Swift and iOS

On Linux or macOS with a Swift toolchain, run `cargo run --locked -p sillok-pack -- test-swift`. This command regenerates the host bindings, stages [a local Swift package](../../../platform/ios/Bridge/Package.swift) and runs [eight XCTest cases](../../../platform/ios/Tests/NativeTests.swift) against the Rust library, including multiple reminder times, completion, Undo, recovery, stale edits, notification reservations, sheet identity and date conversion. The test package contains the portable Swift sources. It does not link SwiftUI, Keychain, AlarmKit or notification delegates.

For a device or simulator build, use Apple Silicon, Xcode with the iOS 26 SDK or newer and XcodeGen 2.49.1 or newer. Run `cargo run --locked -p sillok-pack -- ios` to stage the device and simulator archives, generate Swift bindings and artwork and generate `platform/ios/Sillok.xcodeproj`. Select the Sillok scheme and a dedicated destination. Run the test action before opening a synthetic profile. The [project](../../../platform/ios/project.yml) targets iOS 17 and weak-links AlarmKit. Device testing requires the correct team, application identifier and notification entitlements.

## Mobile wake signals

Push is optional. A relay with no provider settings advertises no mobile push capabilities. Users opt in on each device. A [background APNs message](https://developer.apple.com/documentation/usernotifications/pushing-background-updates-to-your-app) carries only `content-available`. [FCM HTTP v1](https://firebase.google.com/docs/reference/fcm/rest/v1/projects.messages) carries only `wake=2` as application data. Neither contains a task, archive ID or due time. The provider can observe the installation and traffic timing. The app fetches authenticated changes by cursor and reconciles local alerts. Providers can delay or drop a signal. Foreground reconciliation remains available without push.

Configure the relay using private, service-readable files. Never package these credentials in the clients.

- **Both providers** require `SILLOK_PUSH_KEY_FILE` containing a fresh, independent 32-byte secret encoded as unpadded base64url. Keep this key alongside the recovery material for encrypted endpoints. `SILLOK_PUSH_TLS` defaults to `strict`. Test the intended provider and OAuth endpoints for hybrid TLS support before deployment. `compatible` explicitly permits classical TLS for outbound signals only.
- **Apple** requires `SILLOK_APNS_KEY_FILE` pointing to the signing key, `SILLOK_APNS_TEAM`, `SILLOK_APNS_KEY_ID`, `SILLOK_APNS_TOPIC` matching the bundle ID and `SILLOK_APNS_ENVIRONMENT` set to `sandbox` or `production` to match the signed entitlement. The relay coalesces attempts for 21 minutes per registration and requests immediate expiry.
- **Firebase** requires `SILLOK_FCM_ACCOUNT_FILE` pointing to the messaging service account JSON for the same project as the four public Gradle values. The [FCM manifest](../../../platform/android/app/src/fcm/AndroidManifest.xml) opts into [installation ID registration](https://firebase.google.com/docs/cloud-messaging/android/get-started#enable-registration-via-firebase-installation-id). The SDK starts only after consent. A changed installation while locked leaves a local retry marker. The relay coalesces attempts for 30 seconds per registration and sets a five-minute lifetime.

The relay tests construct real HTTP requests with synthetic credentials and inspect the serialized payloads without sending them. Emulator tests verify the packaged registration flags. Real delivery still requires a configured project, signed applications and a hardware check.

## Delivery checks before distribution

Each platform reserves at most 48 requests across all archives. Test denied permissions, a late wake, a zone change, a silent push after another device completes an item, a cancelled reminder and an explicit lock while a banner is visible. Confirm stale buttons cannot create a second action. Compare the user's calendar day with the recorded time around a repeated hour. Verify the permission explanation and the displayed delivery horizon after each change.

[Android](../../../platform/android/app/src/main/kotlin/dev/cyh/sillok/Alarms.kt) uses inexact delivery by default and tries exact scheduling for a strong alert with permission. [iOS](../../../platform/ios/Sillok/Delivery.swift) uses local notifications and can request [AlarmKit](../../../platform/ios/Sillok/AlarmDelivery.swift) for stronger alerts on supported devices. Exercise channel settings, device focus modes, reboot, battery restrictions, push enrollment, physical key protection and actual delivery on hardware. A reservation accepted by the OS is insufficient evidence that a banner appeared.
