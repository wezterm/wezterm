# WezTerm Companion for Android

Get a notification on your phone when a program running in WezTerm on your computer needs you, and answer it with a tap or by voice.

The typical case is a long running AI coding agent: you start it, walk away, and it stops to ask for permission or for a decision.
Without the companion you might come back hours later to find it waiting the whole time.

Version 0.0.1.

## What it does

- Connects to WezTerm on your computer over SSH, with key or OpenSSH certificate authentication.
- Follows the content of every tab and pane through WezTerm's own mux protocol.
- Detects when a pane is waiting for you:
  - menus, such as an agent's "Do you want to proceed? 1. Yes 2. No" permission prompt or an arrow-key selection list,
  - yes/no confirmations such as `[Y/n]`,
  - "press Enter to continue",
  - free form questions,
  - a busy pane that went quiet, for example an agent that finished its task.
- Forwards terminal bells and notifications that programs send with OSC 9 or OSC 777.
- Shows a notification with one button per option, plus an inline reply when a text answer makes sense.
- In the app, shows the pane's text sized for the phone, big buttons for the options, a row of keys (Enter, Esc, arrows, Tab, Ctrl-C, ...), and a reply box with speech to text.
- Holds notifications while you are typing into WezTerm on the computer, since you are evidently there.

## How it works

```
 Android app (Kotlin, Jetpack Compose)
   UI · foreground service · notifications · speech input
        │  UniFFI generated Kotlin bindings (JNA)
 companion/core (Rust)
   wezterm-ssh (libssh) ──ssh──▶ `wezterm cli proxy` on the computer ──▶ WezTerm GUI or mux server
   codec (mux protocol) · pane model · attention detection
```

The Rust core in `companion/core` reuses the crates of this repository rather than re-implementing anything:

- `wezterm-ssh` establishes the SSH session.
  The private key is staged in app-private storage only for the duration of authentication; libssh picks up `<key>-cert.pub`, which is how certificate authentication works.
- On the computer it runs `wezterm cli --no-auto-start proxy`, exactly like a WezTerm `ssh_domain` with `multiplexing = "WezTerm"` does.
  This connects to the running WezTerm GUI, or to `wezterm-mux-server` when "Prefer a mux server" is set.
- The `codec` crate speaks the mux protocol, so the app stays compatible with this fork's mux by construction.
  The server pushes changes for every pane, so the phone doesn't poll.
- `detect.rs` turns the visible text of a pane into an `Attention`: a prompt, some context, and options with the exact key presses that pick each one.
  Keys are sent as key events so the server encodes them for the pane's current mode.

The Android app lives in `companion/android` and is a regular Gradle project.
Its build compiles the Rust core for each Android ABI with `cargo ndk` and generates the Kotlin bindings with `uniffi-bindgen`.

## Setting up the computer

1. Install a WezTerm built from this repository.
   The mux protocol version (`CODEC_VERSION` in `codec/src/lib.rs`) of the computer and the app must match; the app shows its version under Settings, About.
2. Make sure the computer accepts SSH connections from the phone, for example over your LAN or a VPN such as Tailscale.
   On Android 17 and later, the app needs the local network permission to reach a computer on your LAN; it asks for it when you add the first computer.
3. Choose how the phone authenticates:
   - **Certificate**: generate a key in the app, share its public key to the computer, and sign it with your SSH CA:

     ```console
     $ ssh-keygen -s ~/.ssh/user_ca -I my-phone -n "$USER" -V +52w phone.pub
     ```

     Import the resulting `phone-cert.pub` in the app.
     The server needs `TrustedUserCAKeys` pointing at the CA's public key in `sshd_config`.
   - **Authorized key**: generate a key in the app and append its public key to `~/.ssh/authorized_keys`.
   - **Existing key**: import an OpenSSH private key (and its certificate, if any).
4. WezTerm on macOS is usually not on the `PATH` of non-interactive SSH sessions.
   The app looks in the usual install locations (`/Applications/WezTerm.app/...`, Homebrew, `~/.local/bin`, ...); set the path in the computer's advanced settings if yours is elsewhere.

### Getting the most out of agent notifications

The detector works from the screen content alone, so nothing needs to be configured for menus and questions.
Programs that announce themselves work even better: configure your agent to send terminal notifications (OSC 9) or ring the bell when it needs input, and the companion forwards them.

## Building

Requirements: a recent stable Rust, the Android SDK with NDK r30, a JDK 17+, and `cargo-ndk`:

```console
$ rustup target add aarch64-linux-android x86_64-linux-android
$ cargo install cargo-ndk
```

Open `companion/android` in Android Studio, or build from the command line:

```console
$ cd companion/android
$ ./gradlew assembleDebug
```

The ABIs that are built are set by `companion.abis` in `companion/android/gradle.properties`.

### Testing

```console
$ cargo test -p wezterm-companion-core
```

The `probe` example connects the way the app does and prints what the app would be told, which is handy for tuning the detection against real sessions:

```console
$ cargo run -p wezterm-companion-core --example probe -- \
    --host my-mac --user me --key ~/.ssh/id_ed25519 --cert ~/.ssh/id_ed25519-cert.pub --trust
```

## Security notes

- Private keys, passphrases and passwords are encrypted with an AES key held in the Android Keystore.
- The app is excluded from cloud backup and device transfer.
- The server's host key is verified against a per-computer `known_hosts` file; the first connection asks you to confirm the fingerprint.
- Option buttons in notifications only act if the same prompt is still on screen, so a stale notification can't send keys to something else.
