{
  description = "SyncMark: smart bookmark firmware core and BookOrbit companion";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      devShells = nixpkgs.lib.recursiveUpdate (forAll (pkgs: {
        # On macOS skip nixpkgs' C toolchain: its CC/LD/NIX_* variables leak into
        # xcodebuild and break linking ("Unknown options: -Xlinker ..."). Xcode's clang
        # is used for everything there.
        default = (if pkgs.stdenv.hostPlatform.isDarwin then pkgs.mkShellNoCC else pkgs.mkShell) {
          # Rust comes from rustup, pinned by rust-toolchain.toml: cargokit (used by
          # flutter_rust_bridge) installs the iOS/Android targets through rustup.
          packages = with pkgs; [
            rustup
            flutter_rust_bridge_codegen
            pkg-config
            curl
            # Flashing the nRF52840 DK (`cargo run --release` in firmware/).
            probe-rs-tools
            # Backing up and flashing the Xteink X4 (ESP32-C3) over USB: firmware-esp/README.md.
            espflash
          ]
          # On macOS use Xcode plus the Flutter SDK matching `app/.flutter-version`; nixpkgs'
          # Flutter cannot drive Xcode builds.
          ++ lib.optionals stdenv.hostPlatform.isLinux [ flutter ];

          # nrf-sdc-sys / nrf-mpsl-sys (firmware BLE) generate their bindings with bindgen.
          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";

          shellHook = ''
            export RUSTUP_HOME="''${RUSTUP_HOME:-$HOME/.rustup}"
            export PATH="''${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
          ''
          # mkShell's stdenv points DEVELOPER_DIR/SDKROOT at nixpkgs' apple-sdk and puts
          # xcbuild's xcrun on PATH, which hides xcodebuild: Flutter then reports
          # "Application not configured for iOS". Use the real Xcode instead.
          + pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isDarwin ''
            export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
            unset SDKROOT MACOSX_DEPLOYMENT_TARGET
            PATH="$(printf '%s' "$PATH" | tr ':' '\n' | grep -v -- '-xcbuild-' | paste -sd: -)"
            export PATH
          ''
          + ''

            # testcontainers talks to the Docker API; on a podman host point it at the user socket.
            if [ -z "''${DOCKER_HOST:-}" ] && [ -S "''${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/podman/podman.sock" ]; then
              export DOCKER_HOST="unix://''${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/podman/podman.sock"
              export TESTCONTAINERS_RYUK_DISABLED=true
            fi
          '';
        };

        # End-to-end tests against a containerised BookOrbit (see e2e/README.md):
        # `nix develop .#e2e`.
        e2e = pkgs.mkShell {
          packages = with pkgs; [
            curl
            zip
            (python3.withPackages (p: [ p.playwright ]))
          ];
          PLAYWRIGHT_BROWSERS_PATH = "${pkgs.playwright-driver.browsers}";
          PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS = "true";
        };
      }))
      {
        # Android SDK + NDK + emulator for building and testing the app on Linux:
        # `nix develop .#android` (unfree; the SDK licences are accepted here). See app/README.md.
        x86_64-linux.android =
          let
            pkgs = import nixpkgs {
              system = "x86_64-linux";
              config = {
                allowUnfree = true;
                android_sdk.accept_license = true;
              };
            };
            # Builds: compileSdk 36 (plus what plugins compile against), Flutter's ndkVersion.
            build = pkgs.androidenv.composeAndroidPackages {
              platformVersions = [ "34" "35" "36" ];
              buildToolsVersions = [ "35.0.0" "36.0.0" ];
              includeNDK = true;
              ndkVersions = [ "28.2.13676358" ];
              # The `jni` Dart package (used by path_provider_android) builds with CMake 3.22.1.
              includeCmake = true;
              cmakeVersions = [ "3.22.1" ];
            };
            # Emulator with one Android 16 (API 36) image, for Live Updates. Kept apart so the
            # other platforms do not pull in their ~4 GB images.
            emulator = pkgs.androidenv.composeAndroidPackages {
              platformVersions = [ "36" ];
              includeEmulator = true;
              includeSystemImages = true;
              systemImageTypes = [ "google_apis" ];
              abiVersions = [ "x86_64" ];
              includeCmake = false;
            };
            sdk = "${build.androidsdk}/libexec/android-sdk";
          in
          pkgs.mkShell {
            inputsFrom = [ self.devShells.x86_64-linux.default ];
            packages = [ build.androidsdk pkgs.jdk17 ];
            # avdmanager / emulator for the test image: see app/README.md (Android emulator).
            ANDROID_EMULATOR_SDK = "${emulator.androidsdk}/libexec/android-sdk";
            ANDROID_HOME = sdk;
            ANDROID_SDK_ROOT = sdk;
            ANDROID_NDK_HOME = "${sdk}/ndk/28.2.13676358";
            JAVA_HOME = pkgs.jdk17.home;
            # AGP fetches aapt2 from Maven as a generic Linux binary, which NixOS cannot run.
            GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${sdk}/build-tools/36.0.0/aapt2";
            shellHook = self.devShells.x86_64-linux.default.shellHook + ''
              export ANDROID_USER_HOME="''${ANDROID_USER_HOME:-$HOME/.android}"
              export ANDROID_AVD_HOME="$ANDROID_USER_HOME/avd"

              # Gradle 9 refuses plugin projects in read-only directories, and the Nix Flutter
              # SDK (with integration_test, a dev dependency) is in the store. Point
              # integration_test at a writable copy through a git-ignored pubspec_overrides.yaml.
              flutter_root="$(dirname "$(dirname "$(readlink -f "$(command -v flutter)")")")"
              it_copy="''${XDG_CACHE_HOME:-$HOME/.cache}/syncmark/integration_test-$(basename "$flutter_root")"
              if [ ! -d "$it_copy" ]; then
                mkdir -p "$(dirname "$it_copy")"
                cp -rL "$flutter_root/packages/integration_test" "$it_copy"
                chmod -R u+w "$it_copy"
              fi
              repo_root="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
              if [ -d "$repo_root/app" ] && [ ! -e "$repo_root/app/pubspec_overrides.yaml" ]; then
                printf 'dependency_overrides:\n  integration_test:\n    path: %s\n' "$it_copy" > "$repo_root/app/pubspec_overrides.yaml"
              fi
            '';
          };
      };

      formatter = forAll (pkgs: pkgs.nixfmt-rfc-style);
    };
}
