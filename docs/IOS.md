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
(`gh workflow run ios.yml`) or by the TestFlight workflow. It does not run on
pull requests.

## Regenerate `gen/apple`

Needs Xcode, `brew install xcodegen cocoapods` and the two rustup targets
above. In `apps/desktop`, move `src-tauri/gen/apple` aside, run
`pnpm tauri ios init`, and check the new project in without `build/`,
`Externals/`, `Pods/` or `xcuserdata/`. It must name `dev.hulahoop.ui` and
`92UMMZW83F`.

## What the iOS app does not have

The mobile shell (`src-tauri/src/mobile`) registers one command, `shell_info`.
The page asks it once at start and turns off everything that needs the desktop
shell. So on iOS there is no local server ("This Mac"), updater, menu, tray,
dock badge, sounds or traffic lights, and links do not open in the browser yet.
An address typed without a scheme means `https`, because iOS refuses plain
`http`.
