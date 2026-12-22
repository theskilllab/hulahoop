# The iOS app

iOS is another target of `apps/desktop`: the same Tauri project and the same
page as the Mac and Linux app. On iOS the app only signs in to a server.

## Identifiers

- **Mac and Linux:** `dev.hulahoop.desktop`, in `apps/desktop/src-tauri/tauri.conf.json`.
  It must not change.
- **iOS:** `dev.hulahoop.ui`, in `apps/desktop/src-tauri/tauri.ios.conf.json`
  and in the generated Xcode project under `src-tauri/gen/apple`. It is
  registered with Apple and must not change.
- **Apple team:** `92UMMZW83F`, in the same two places.

Tauri merges `tauri.ios.conf.json` over `tauri.conf.json` (JSON Merge Patch)
only when it builds for iOS. The iOS file replaces the whole `windows` list, so
a window option added to `tauri.conf.json` later does not reach iOS until it is
added there too.

## Build for the simulator

On a Mac with Xcode, using a rustup toolchain (not the nix shell: its linker
writes `/nix/store` paths into Apple binaries):

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
pnpm --prefix apps/desktop install --frozen-lockfile
cd apps/desktop
pnpm tauri ios build --target aarch64-sim --debug   # or: pnpm tauri ios dev
```

CI does the same in `.github/workflows/ios.yml`, started by hand
(`gh workflow run ios.yml`). It does not run on pull requests.

## TestFlight

`.github/workflows/testflight.yml` builds the app for devices on a GitHub
macOS runner (`macos-26`, for Xcode 26, the oldest Apple accepts), lets Apple
sign it and uploads it to TestFlight. It starts by hand
(`gh workflow run testflight.yml --repo theskilllab/hulahoop`) and on every
pushed `v*` tag, pre-releases included. It never runs on pull requests, and
the Mac release (`release.yml`) does not depend on it.

### Secrets

Repository secrets on `theskilllab/hulahoop` (Settings, Secrets and variables,
Actions), all from the App Store Connect API key named `hulahoop-testflight`
(Admin access):

| Secret | What it must contain |
| --- | --- |
| `TESTFLIGHT_API_KEY_ID` | The key's Key ID, as shown in the Key ID column (10 characters). |
| `TESTFLIGHT_API_ISSUER_ID` | The Issuer ID shown above the keys table (a UUID). |
| `TESTFLIGHT_API_KEY_P8` | The whole text of the downloaded `AuthKey_<Key ID>.p8` file, including the `-----BEGIN PRIVATE KEY-----` and `-----END PRIVATE KEY-----` lines. Not base64. |

```sh
gh secret set TESTFLIGHT_API_KEY_P8 --repo theskilllab/hulahoop < AuthKey_XXXXXXXXXX.p8
gh secret set TESTFLIGHT_API_KEY_ID --repo theskilllab/hulahoop
gh secret set TESTFLIGHT_API_ISSUER_ID --repo theskilllab/hulahoop
```

A run with one of them missing fails in its first step and names it. The Mac
release's `APPLE_API_*` secrets belong to another key and are not read here.
To receive builds, a person must be an internal tester of the app in
TestFlight.

### Signing

Signing is automatic. Tauri reads the key through `APPLE_API_KEY`,
`APPLE_API_ISSUER` and `APPLE_API_KEY_PATH` (set only in the build step) and
exports with `-allowProvisioningUpdates`, so Xcode asks Apple for a
cloud-managed distribution certificate and an App Store profile and renews
them itself. Nobody creates a certificate or a profile, and nothing stored in
the repository expires. The key file is written to
`~/.appstoreconnect/private_keys` for the build and the upload, and removed at
the end of the run whether it passed or not.

### Version and build number

- The version is the tag of a tag run, or, for a manual run, the nearest `v*`
  tag behind the commit (`scripts/ios-version.sh`). The `v` and any
  pre-release suffix are dropped: `v0.3.0-rc1` is delivered as `0.3.0`. A run
  with no such tag fails.
- The build number is the workflow's run number (`github.run_number`), so it
  rises by one on every run.
- Re-running a run whose upload succeeded is refused by the store, because the
  build number is the same: start a new run instead. Renaming or recreating
  the workflow file restarts the count.

### Encryption and processing

`apps/desktop/src-tauri/Info.ios.plist` sets `ITSAppUsesNonExemptEncryption`
to `false`, a statement to Apple that the app uses only exempt encryption (the
system's HTTPS). Without it each build waits at "Missing Compliance" in
TestFlight until someone answers on the website.

The run ends when the upload is accepted (`scripts/testflight-upload.sh`
fails it with the store's message otherwise). It does not wait for Apple's
processing; a processing failure arrives by Apple's e-mail.

## Regenerate `gen/apple`

Needs Xcode, `brew install xcodegen cocoapods` and the two rustup targets
above. In `apps/desktop`, move `src-tauri/gen/apple` aside, run
`pnpm tauri ios init`, and check the new project in without `build/`,
`Externals/`, `Pods/` or `xcuserdata/`. It must name `dev.hulahoop.ui` and
`92UMMZW83F`.

Then create `src-tauri/gen/apple/assets/.gitkeep` again, as an empty file,
and check it in. `tauri ios init` leaves `assets/` empty, git stores no empty
folder, and the Xcode project copies `assets` into the app, so a clone
without the file does not build. `just test` fails when it is missing
(`crates/cli/tests/ios_assets_folder.rs`).

## Push notifications

The app is told about a question, a stopped task, a pull request to review
and a Done task while it is closed or in the background. The server decides
what to push (the same rule as the Inbox, held to `fixtures/inbox-rule.json`)
and sends it through the push relay, which holds the APNs key and the fixed
lines of text. The app holds no notification text.

- **Plugin.** `tauri-plugin-notifications` (Rust, iOS only, feature
  `push-notifications`) and `@choochmeque/tauri-plugin-notifications-api`
  (npm), both pinned to `0.5.0-rc.18`: 0.5 has only release candidates, and a
  candidate may change between candidates. Move both to `0.5` once it is
  released. The plugin is added in `mobile::run()`, and its permission
  `notifications:default` is granted to the `main` window by a capability in
  `tauri.ios.conf.json`, so the Mac build never sees it.
- **Commands.** The mobile shell registers `shell_info`, `set_dock_badge`
  (the icon's badge, from the same `dock` module as the Mac's) and
  `push_environment`, which answers `sandbox` in a debug build and
  `production` otherwise: a device token works only on the APNs host it was
  issued for. Its fourth command is `open_url`: it opens a web address, and
  nothing else, in the system browser through `tauri-plugin-opener`, an
  iOS-only dependency loaded in `mobile::run()`. Called from Rust, it needs no
  capability.
- **When the app asks.** With permission already granted it registers at
  every start and sign-in. Never asked (`hulahoop.push.asked` in
  `localStorage`), it asks the first time the workspace has a task in
  progress, in review or blocked. After a refusal it never asks again; a
  grant made later in iOS Settings is picked up at the next start.
- **What it sends.** `PUT /auth/device` (`docs/AUTH.md`) with the workspace on
  screen, `apple`, the token, the environment and the Sounds switch; again
  when the workspace, the token or the switch changes. Any failure, a 404 from
  an older server included, is ignored.
- **A tap** on a Done task opens the task; any other opens the Inbox on the
  item. A tap that started the app waits until the task list is loaded.
- **The badge** is the Inbox count, as on the Mac. iOS draws it only once
  notifications are allowed.
- **In front**, a notification shows nothing and plays nothing; the app is
  already on screen.
- Registering a device is not something a person does or reads in the app,
  and Lumi has no device, so there is no person tool for it.

### What `gen/apple` needs

`hulahoop-desktop_iOS.entitlements` holds `aps-environment` =
`development`; Xcode writes `production` when it signs for the store.
`tauri ios init` writes an empty file over it, so write the key back after
regenerating. `just test` fails without it
(`crates/cli/tests/ios_push.rs`), and also when the capability leaves
`tauri.ios.conf.json`.

### The owner's steps

1. Apple developer account, Identifiers, `dev.hulahoop.ui`: enable Push
   Notifications. No certificate.
2. Keys: create a key with Apple Push Notifications service. The `.p8` file
   goes into the relay only (the relay README's step 4), with the team ID and
   the topic `dev.hulahoop.ui`. No step asks to see it.
3. Deploy the relay as its README says and check `/health`.
4. Start the server with `--push-relay <address>` or `HULAHOOP_PUSH_RELAY`
   until the address is the built-in default.
5. `gh workflow run ios.yml`, then `gh workflow run testflight.yml`; install,
   sign in, start a task, allow notifications.
6. Confirm on the device: banner and sound for a question and a Done task,
   the badge equal to the Inbox count, a tap opening the item, the Sounds
   switch silencing the sound.

## What the iOS app does not have

The mobile shell (`src-tauri/src/mobile`) registers only the four commands
above. The page asks `shell_info` once at start and turns off everything that
needs the desktop shell. So on iOS there is no local server ("This Mac"),
updater, menu, tray, in-app sounds or traffic lights.
An address typed without a scheme means `https`, because iOS refuses plain
`http`.

## Phone layout

On an iPhone the app has five tabs (Inbox, Tasks, Pull requests, Cost control
and Settings) and Lumi, which opens full screen with Back to the tab it was
opened from. Agents, Milestones, Artifacts, Routines, Projects, Skills,
Workflow, Connectors, Activity and Workspace settings are not reachable: a
command or link to one of them ends on Tasks (`DEVICE_SCREENS` in
`src/devices.ts`). The phone's rules are CSS scoped to
`html[data-device="phone"]`, in `src/phone*.css` and in each component's own
sheet.

Settings on a phone is the theme and sounds only. A GitHub token is added on
the Mac, so the Pull requests screen says "on your Mac" there and offers no
Settings link.

### Swipe back

The web view does not give iOS's own edge swipe, so the app recognises it in
`src/swipeBack.ts`: a touch that starts within 24 px of the left edge
(`EDGE`), ends at least 70 px to the right (`MIN_RIGHT`) and drifts less than
60 px up or down (`MAX_DRIFT`) presses the newest back control on screen. A
back control registers itself with `useBackControl(onBack, shown)` from
`src/backControl.ts` while it shows (a task's Back, a transcript's Back,
Lumi's Back, an Inbox item's pushed detail and a pull request's Back), so the
swipe does what that control does. On a tab screen nothing is registered and
the swipe does nothing. While a dialog, sheet or dropdown is open the swipe is
inert, since those close with Done, Cancel or Close.

The listeners are passive and never prevent a default, so the board's
sideways scroll and a diff's keep working, from the edge too. The screen does
not follow the finger: two of the back controls swap content in place, and
following would need a non-passive `touchmove` that takes the touch from the
web view's own scrolling.
