# Linux packages

The essential install steps are in the README's "Linux packages"
section; this document is the longer reference.

Installable packages for Debian/Ubuntu and Arch Linux. Both install the
GUI (`t1-keyboard-config-gui`), the CLI (`t1-keyboard-config`), a
desktop entry, the app icon, and the udev rule for the T1 keyboard
(VID 1189 / PID 8890), so the device is accessible without root.

## Debian / Ubuntu (.deb)

Download `t1-customizer_1.0.6_amd64.deb` from the
[GitHub release](https://github.com/drkai-lab/T1-Customizer/releases/tag/v1.0.6)
and install it with apt (which resolves dependencies):

```bash
sudo apt install ./t1-customizer_1.0.6_amd64.deb
```

(`sudo dpkg -i t1-customizer_1.0.6_amd64.deb` also works; run
`sudo apt -f install` afterwards if dpkg reports missing dependencies.)

To build the package yourself from a checkout:

```bash
sudo apt install libgtk-3-dev libayatana-appindicator3-dev pkg-config
./packaging/build-deb.sh   # writes dist-deb/t1-customizer_<version>_amd64.deb
```

## Arch Linux (PKGBUILD)

The PKGBUILD lives in `packaging/arch/` and builds from the v1.0.6
source tarball:

```bash
cd packaging/arch
makepkg -si
```

## After installing: replug the keyboard

Both packages ship `/usr/lib/udev/rules.d/99-t1-keyboard.rules`, which
grants the locally logged-in user access to the T1's hidraw and USB
device nodes (`uaccess`). The package install reloads the udev rules,
but a keyboard that is already plugged in keeps its old permissions —
**unplug and replug the T1 once** after the first install (or reboot).

Dial volume control additionally uses `wpctl` from the
`pipewire-utils` package (a Recommends on Debian, an optdepend on
Arch).
