---
title: "Build an APK"
description: "Build and sign an Android app for distribution."
---

Run build commands from your app directory after completing [setup](/get-started).

## Development build

```sh
ink build --debug
```

This builds a development APK without a release signing key.

## Release build

Create a signing key once and keep a backup. Updates to an installed app must use the same key.

```sh
keytool -genkeypair -keystore release.jks -alias app -keyalg RSA -keysize 3072 -validity 10000
```

Add its location to `ink.toml`:

```toml
[signing]
keystore = "release.jks"
key_alias = "app"
certificate_sha256 = "<SHA-256 certificate fingerprint>"
```

Read the SHA-256 fingerprint with `keytool -list -v -keystore release.jks -alias app` and set `certificate_sha256` to that value. Colons are accepted. Ink checks the signed APK against this fingerprint.

Set `INK_KEYSTORE_PASSWORD` in your shell or secret manager. If the key has a different password, set `INK_KEY_PASSWORD` too. Otherwise, Ink uses the keystore password.

```sh
ink build
```

Ink verifies the release APK’s signature, certificate, manifest, development assets, compression and native library alignment before copying it to `dist/`. Declare intentional native permissions and exported components in `android/src/main/AndroidManifest.xml`; undeclared additions from dependencies fail verification. Compiled apps preserve string literals, so keep credentials out of application code and `INK_PUBLIC_` environment variables.

Run `ink check` first to find what a release would refuse. It checks formatting and lint rules, and compiles the app as a release does, without building an APK. It runs every step, so that you see all the problems at once. See [Find code that cannot run](/javascript#find-code-that-cannot-run).

Ink writes the signed APK to `dist/`. Keep keystores and passwords out of version control.

Release APKs use `<app-name>-<version>.apk`; development APKs add `-debug`.

Before distributing an update, increase `version_code` in `ink.toml`. Use `version` for the human-readable version number.

`ink info` shows configuration and built APKs without compiling. Its cached JavaScript size, capabilities and permissions describe the last successful compilation; run `ink check` to refresh them.

## Review permissions

`ink check` lists the Android permissions your release will ask for, and a release build lists those of its APK. The capabilities that need each permission follow its name:

```txt
└── Release permissions
    ├── POST_NOTIFICATIONS     notifications-schedule
    └── RECEIVE_BOOT_COMPLETED notifications-schedule
```

A release includes only what its code can use. An unused import adds no permission, and neither does code that Ink removes, such as a feature behind an `INK_PUBLIC_` variable that is off. The following features ask for more only when you use them:

| Feature | Added permissions |
| --- | --- |
| Show or cancel a notification | `POST_NOTIFICATIONS` |
| Schedule a notification | `RECEIVE_BOOT_COMPLETED` |
| Schedule with `exact: true` | `SCHEDULE_EXACT_ALARM` |
| Use the default location | None |
| Request or watch a position | `ACCESS_COARSE_LOCATION`, `ACCESS_FINE_LOCATION` |
| Track in the background | `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_LOCATION`, `POST_NOTIFICATIONS` |
| Browse images | `READ_MEDIA_IMAGES` |
| Browse videos | `READ_MEDIA_VIDEO` |
| Rotate or delete media | `MANAGE_MEDIA`, `MANAGE_EXTERNAL_STORAGE` |

`MediaPicker` also includes `INTERNET` and `ACCESS_NETWORK_STATE`, because it displays images.

When Ink cannot tell which value your code passes, for example a `kind` that you read from storage, it includes the permissions for every value. To keep a permission out, write the value in the call:

```tsx
<MediaPicker kind="image" onSelect={select} />
```

Requesting a permission by name with `lightos.requestPermission` also includes that permission when a package you import provides the feature.

Permissions you declare in `android/src/main/AndroidManifest.xml` appear with that path as their reason.

Development builds from `ink dev` and `ink build --debug` include everything an imported package can use, so you can add a call without reinstalling the app. Their permissions do not match those of a release. `ink info` labels permissions from a development build.

## Read a crash report

To keep releases small, their native library contains no symbols and no messages for internal errors. Ink saves the symbols of each release in `dist/symbols/<app-name>-<version>/`. Keep this folder for as long as people use the release, because another build does not match its crash reports.

Save the report from the phone, then pass it to `ndk-stack` from the Android NDK. It replaces the addresses with the names of functions and their lines:

```sh
adb logcat -d -b crash > crash.txt
$ANDROID_HOME/ndk/<version>/ndk-stack -sym dist/symbols/<app-name>-<version> -dump crash.txt
```

A report shows where the library stopped and the function that called it, but not the calls before that. Errors in JavaScript still appear in the log with their message.

## Release through GitHub Actions

New apps created with `ink create` include **Prepare Release** and **Release** workflows. Add them to an existing app with:

```sh
ink setup release
```

The workflows use `main`. Setup refuses to overwrite files with different contents; move those files aside before regenerating, then merge any customisations.

Run `ink install` and commit `package.json` and `bun.lock` to pin the app to a published Ink version.

Create a signing key as described above, then add its contents and password as repository Actions secrets:

```sh
base64 < ~/.keystores/app-release.jks | gh secret set INK_KEYSTORE_BASE64
gh secret set INK_KEYSTORE_PASSWORD
```

Set the repository variable `INK_SIGNING_CERT_SHA256` to the certificate fingerprint. The fingerprint is public; keep the private key and passwords in Actions secrets.

Run these commands from the app's GitHub checkout. The password command prompts privately. If the key has a separate password, add `INK_KEY_PASSWORD` too. Set the repository variable `INK_KEY_ALIAS` if the alias differs from `app`.

Allow GitHub Actions to create pull requests in the repository's Actions settings. Run **Prepare Release** with a version newer than the current app version. It opens a PR updating `version` and incrementing `version_code` in `ink.toml`.

Merge the PR to release. The workflow checks the version tag is free, installs the pinned Ink release and its build tools, runs the app's `check` script, then builds and verifies the signed APK. It tags the commit only when the build succeeds. The GitHub release contains the APK and `SHA256SUMS`. Versions with a prerelease suffix produce GitHub prereleases.

To try the build first, run **Release** manually with publishing unchecked. Download the `signed-apk` workflow artifact when it completes. This does not create a tag or GitHub release.

A failed build leaves no tag. Push a fix, then run **Release** manually with publishing checked. If publishing fails after the tag is created, rerun the job on the same commit. A tag pointing elsewhere requires a new version. Signing configuration stays on the runner, and the temporary keystore is removed when the job finishes.
