# Publishing NEXUS

Same flow as RetroTask and RetroExplorer. The AUR package is called **`nexus-hub`**
(the binary and menu entry are still just "nexus" / "NEXUS"), because short names like
`nexus` are easy to clash with. Check the name is free first:
<https://aur.archlinux.org/packages?K=nexus-hub>.

## 0. Getting the folder (LocalSend)

`NEXUS.zip` comes over LocalSend (it lands in `~/Downloads` by default). On CachyOS:

```sh
cd ~/Downloads        # or wherever LocalSend saved it
unzip NEXUS.zip       # makes a NEXUS folder (includes the hidden .github and .gitignore)
cd NEXUS
```

You need `git`, `cargo` (or `rustup`), `npm` and `webkit2gtk-4.1`, which
`makepkg -s` installs for you. The maintainer line in `aur/PKGBUILD` already has your
email, same as RetroTask.

Optional quick try before publishing (no install):

```sh
npm ci && npm run tauri dev       # opens NEXUS from the source folder
```

## 1. GitHub

1. Create a **public** repo named `nexus` under `praneethashok14` (empty, no README).
2. From the `NEXUS` folder:

   ```sh
   git init -b main
   git add .
   git commit -m "NEXUS 0.1.0"
   git remote add origin git@github.com:praneethashok14/nexus.git
   git push -u origin main
   git tag -a v0.1.0 -m "NEXUS 0.1.0"
   git push origin v0.1.0
   ```

3. Check the **Actions** tab goes green: it type-checks, runs the Rust tests and builds
   the Arch package in an Arch container.

## 2. Test on CachyOS

```sh
cd aur
makepkg -si                           # downloads the tag, builds (a few minutes), tests, installs
namcap PKGBUILD *.pkg.tar.zst         # optional lint
makepkg --printsrcinfo > .SRCINFO     # regenerate whenever PKGBUILD changes
```

Open NEXUS from the app menu. Things worth clicking through:

- Settings → AI providers → Ollama (local) → Test connection (needs `ollama` running).
- Paste an API key for one cloud provider, Save to wallet, Test connection, then chat.
- Copy some text in another app and check it shows up in Clipboard.
- Automation → New rule → "When NEXUS starts → Show a notification", Run now.
- Press **Meta+Space**: Nexus Search should open and take typing straight away. Try
  `firefox`, a file name, `bluetooth`, `aur yay`, then something nonsense to see the
  Ask AI / Search Google / Run command options. If Meta+Space does nothing, log out and
  back in once (Plasma reads new shortcuts at login), or set it in System Settings →
  Keyboard → Shortcuts → NEXUS → "Nexus Search".

## 3. Publish to the AUR

```sh
git clone ssh://aur@aur.archlinux.org/nexus-hub.git aur-repo
cp aur/PKGBUILD aur/.SRCINFO aur-repo/
cd aur-repo
git add PKGBUILD .SRCINFO
git commit -m "Initial upload: nexus-hub 0.1.0"
git push
```

## Releasing an update

1. Bump the version in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json`,
   add a `CHANGELOG.md` entry, run `cargo update -p nexus` so `Cargo.lock` matches.
2. Commit, push, then `git tag -a vX.Y.Z -m "..." && git push origin vX.Y.Z`.
3. In `aur/PKGBUILD` set `pkgver=X.Y.Z`, `pkgrel=1`, run `makepkg --printsrcinfo > .SRCINFO`.
4. Copy both into `aur-repo`, commit, push.

## Releasing 0.2.0 (NEXUS Notch + AI tools)

Everything is already bumped (package.json, Cargo.toml, Cargo.lock, tauri.conf.json,
CHANGELOG, aur/PKGBUILD, aur/.SRCINFO). From the `nexus-hub-git` folder:

```bash
git add -A
git commit -m "NEXUS 0.2.0: NEXUS Notch with Shelf, AI tools"
git push origin main
git tag -a v0.2.0 -m "NEXUS 0.2.0"
git push origin v0.2.0          # don't forget: the AUR builds from this tag
```

Then in your AUR clone (`aur_create/nexus-hub`):

```bash
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO
git commit -m "Update to 0.2.0"
git push
```

New runtime dependency: `gtk-layer-shell` (puts the Notch on top of the screen on
Wayland; it's in `extra`).

## Releasing 1.0.0 (model pickers, Shelf drag-out fix)

Same steps as 0.2.0 with the new number:

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git add -A
git commit -m "NEXUS 1.0.0: model pickers everywhere, Shelf drag-out fix"
git push origin main
git tag -a v1.0.0 -m "NEXUS 1.0.0"
git push origin v1.0.0
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.0.0" && git push
```

Release nexus-widgets 1.1.0 after this, since it needs nexus-hub 1.0.0.

## Releasing 1.0.1 (new logo)

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git add -A
git commit -m "NEXUS 1.0.1: liquid glass logo"
git push origin main
git tag -a v1.0.1 -m "NEXUS 1.0.1"
git push origin v1.0.1
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.0.1" && git push
```

## Releasing 1.0.2 (new logo)

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git add -A && git commit -m "NEXUS 1.0.2: new logo"
git push origin main
git tag -a v1.0.2 -m "NEXUS 1.0.2" && git push origin v1.0.2
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.0.2" && git push
```

## Releasing 1.1.0 (NEXUS Drop)

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git add -A && git commit -m "NEXUS 1.1.0: NEXUS Drop (LocalSend + AirDrop)"
git push origin main
git tag -a v1.1.0 -m "NEXUS 1.1.0" && git push origin v1.1.0
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.1.0" && git push
```

## Releasing 1.2.0 (Virtual Desktop, part 1)

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git push origin main
git tag -a v1.2.0 -m "NEXUS 1.2.0" && git push origin v1.2.0
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.2.0" && git push
```

## Releasing 1.3.0 (Virtual Desktop, part 2: screen mirroring)

1.2.0 was never pushed, so this pushes both commits and tags; the AUR goes straight to 1.3.0.

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git push origin main
git tag -a v1.2.0 468511d -m "NEXUS 1.2.0" && git tag -a v1.3.0 -m "NEXUS 1.3.0"
git push origin v1.2.0 v1.3.0
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.3.0" && git push
```

For the fastest encoder install `gst-plugins-bad` (VA-API on Intel/AMD, NVENC on NVIDIA);
`gst-plugins-ugly` gives the x264 CPU encoder.

After installing on CachyOS: Virtual Desktop → Turn on, then Add device and scan the QR
code with your phone. If the phone can't load the page, run `sudo ufw allow 53318/tcp`.
`journalctl --user -u nexus-vd` shows the service's log.

## Releasing 1.4.0 (Virtual Desktop: extra displays and layouts)

If 1.2.0 and 1.3.0 were never pushed, run the 1.3.0 tag lines first (they tag the older
commits), then this. The AUR goes straight to 1.4.0.

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git push origin main
git tag -a v1.4.0 -m "NEXUS 1.4.0" && git push origin v1.4.0
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.4.0" && git push
```

Extra displays need `xdg-desktop-portal-kde` and `libkscreen` (both come with Plasma).
`journalctl --user -u nexus-vd` shows which virtual output KWin made and the
`kscreen-doctor` call that placed it.

## Releasing 1.4.1 (fix: extra display set to "Replica of")

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
rm -f .git/stale-*
git push origin main
git tag -a v1.4.1 -m "NEXUS 1.4.1" && git push origin v1.4.1
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.4.1" && git push
```

## Releasing 1.4.2 (fix: Notch invisible until its screen is changed)

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git push origin main
git tag -a v1.4.2 -m "NEXUS 1.4.2" && git push origin v1.4.2
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.4.2" && git push
```

## Releasing 1.4.3 (fix: Virtual Desktop only worked once)

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git push origin main
git tag -a v1.4.3 -m "NEXUS 1.4.3" && git push origin v1.4.3
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.4.3" && git push
```

## Releasing 1.5.0 (Claude Code on the Notch)

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git push origin main
git tag -a v1.5.0 -m "NEXUS 1.5.0" && git push origin v1.5.0
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.5.0" && git push
```

## Releasing 1.5.1 (Virtual Desktop keeps its certificate)

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git push origin main
git tag -a v1.5.1 -m "NEXUS 1.5.1" && git push origin v1.5.1
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.5.1" && git push
```

## Releasing 1.6.0 (Notch Mode, and Virtual Desktop shows the certificate warning)

```bash
cd ~/Documents/"pranee kutti"/nexus-hub-git
git push origin main
git tag -a v1.6.0 -m "NEXUS 1.6.0" && git push origin v1.6.0
cd ../aur_create/nexus-hub
cp ../../nexus-hub-git/aur/PKGBUILD ../../nexus-hub-git/aur/.SRCINFO .
git add PKGBUILD .SRCINFO && git commit -m "Update to 1.6.0" && git push
```
