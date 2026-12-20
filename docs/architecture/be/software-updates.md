# Offline desktop updates

`sillok-update` stages a local installer. It never starts the package, extracts an archive, follows a network redirect, changes system trust or installs a background updater. A normal startup needs no update connection. The OS installer, platform signing checks and administrator control still apply. The development packages are unsigned. Do not enable distribution until the bootstrap, private key handling and installers have been reviewed.

## Arch Linux and CachyOS previews

Run `cargo run --locked -p sillok-pack -- desktop --pacman 1` in a checkout on the target Linux architecture. The argument is a positive [package revision](https://man.archlinux.org/man/PKGBUILD.5.en). Increment it for another build of the same application version. The [packager](../../../crates/pack/src/pacman.rs) hands an isolated tar of the staged desktop to [makepkg](https://man.archlinux.org/man/makepkg.8.en). It checks the local dependencies and archive hash, leaves signing off and writes `target/desktop/sillok-preview-<version>-<revision>-<arch>.pkg.tar.zst`. The hash binds this local packaging step to its input. A download still needs authenticated publication and review. The original tar command remains available without `--pacman`.

Inspect the exact local file with `pacman -Qip` and `pacman -Qlp`. The [recipe](../../../platform/linux/PKGBUILD.in) installs the four executables under `/usr/bin` and menu resources under `/usr/share`. It declares a conflict with an existing `sillok` system package. Check for a separate `cargo install` binary or a user launcher earlier in the search path. Keep a backup and close windows, disable any unwanted login entry in Settings and lock the vault before replacing the executables. Use the normal [pacman local upgrade](https://man.archlinux.org/man/pacman.8.en) on a trusted file. Review system package changes and do not weaken signature policy. There is no package install script. First unlock and any [profile migration](sqlite-store.md#migrating-an-earlier-installation) remain explicit. The session needs a desktop notification server for alerts.

Removing `sillok-preview` leaves private profiles, external credentials, recovery materials and per-user preferences in place. After staging the Linux layout, `cargo test --locked -p sillok-pack arch_upgrade_preserves_an_encrypted_profile -- --ignored` runs a [disposable package lifecycle test](../../../crates/pack/src/pacman_tests.rs) with makepkg, fakeroot, pacman and desktop-file-utils. It verifies installed files, reads an encrypted note across two revisions and compares profile digests after removal. The isolated root has no system packages or repositories. The fixture skips dependency resolution there and checks dependencies on the build host.

## Publication

Use two separate offline signing hosts under different custody. On each host, run `sillok-update generate --key private.key --public public.key` in an empty protected directory. Enter a unique passphrase at the terminal. Protect separate offline copies of each encrypted private file. There is no recovery wrapper. Never check keys or signing credentials into the repository or place private material on the relay.

Each key file contains independent Ed25519 and ML-DSA-87 seeds under authenticated encryption. A calibrated Argon2id policy starts at 256 MiB and three passes. The signing domain is distinct from account, device and archive messages. Only the two public files and their ordered pin are distributed. Provision the two roles in a consistent order. Use an independent authenticated channel to publish the pin and minimum integer sequence.

```console
sillok-update pin --publisher publisher.pub --reviewer reviewer.pub
sillok-update trust --publisher publisher.pub --reviewer reviewer.pub --pin PIN --minimum 1
sillok-update status
```

Targets are `desktop-OS-ARCH` from Rust's target constants. Examples include `desktop-linux-x86_64`, `desktop-macos-aarch64` and `desktop-windows-x86_64`. Check the target on the installation host with `status`. The command prints the target even when there is no trusted key pair yet.

Finish platform signing and notarization before signing hashes. Each custodian reviews the exact installer, its build provenance and metadata separately. Run the same command on both hosts with their respective offline keys. Set a UTC expiry in the next 31 days. Distribute the package and both detached signatures over the chosen distribution channel.

```console
sillok-update sign --key private.key --target desktop-linux-x86_64 --version 2.0.0 --sequence 2 --expires EXPIRY --artifact sillok-linux.tar.gz --out publisher.sig
sillok-update sign --key private.key --target desktop-linux-x86_64 --version 2.0.0 --sequence 2 --expires EXPIRY --artifact sillok-linux.tar.gz --out reviewer.sig
```

## Installation and rotation

```console
sillok-update stage --publisher-manifest publisher.sig --reviewer-manifest reviewer.sig --artifact sillok-linux.tar.gz
sillok-update ready
```

The client checks the installed semantic version, durable version and sequence floors, target, expiry, length, BLAKE3 digest and all four signatures. Build metadata alone does not advance semantic precedence. Only identical manifest bodies are accepted. The copy is capped at 2 GiB, written privately, rewound, verified, synchronized and published before replacing the state pointer. A lock serializes trust and staging operations. Repeating a failed stage before the pointer change is safe. Re-run `ready` immediately before handing off to the platform installer. A failure after staging requires either the same verified local package via `ready` or a new version with a higher sequence.

If a publisher is lost or compromised, suspend publication. Obtain replacement public keys and fingerprint out of band. Run `trust` with both new keys, the new pin, `--replace-pin OLD_PIN` and a minimum at least as high as the previously accepted sequence. This invalidates the staged package and preserves the version floor. Reverting an application defect requires a new, higher version, even if it restores old behavior.

The rollback boundary is the local operating system account and the installed binary. A privileged attacker, a restored disk image or deletion of local trust state can defeat a local floor. Reprovision from a recent independently verified floor after restoring a host. An untrusted mirror can withhold new versions. The expiry check relies on a correct clock. These controls cover offline artifact staging only. They do not implement a full [TUF repository](https://theupdateframework.github.io/specification/latest/), online freshness service, App Store trust chain or browser code integrity guarantee.
