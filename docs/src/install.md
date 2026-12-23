# Install

boxvm needs an x86-64 Linux machine with KVM.

1. Install the tools it uses. On Debian and Ubuntu:

   ```console
   $ sudo apt install qemu-system-x86 qemu-utils virtiofsd bubblewrap podman e2fsprogs
   ```

2. Give yourself access to KVM, then log out and in again:

   ```console
   $ sudo usermod -aG kvm $USER
   ```

3. Build boxvm and install it to `~/.local/bin`. [rustup](https://rustup.rs) picks the right toolchain by itself:

   ```console
   $ make install
   ```

The first sandbox downloads a guest kernel. To do that now, or to update the
kernel later, run `boxvm setup`.

boxvm keeps its data in `~/.local/share/boxvm`.

## Windows (WSL 2)

> Not tested yet. The WSL 2 kernel has every feature boxvm needs, so it should
> work on Windows 11. Reports are welcome.

You need Windows 11 on an Intel or AMD processor. Windows 10 and ARM processors
do not give WSL the virtualization support boxvm needs.

1. In PowerShell, run `wsl --update`. Use a WSL 2 distribution such as Ubuntu.
2. Turn on systemd in `/etc/wsl.conf`, if it is not on already:

   ```ini
   [boot]
   systemd=true
   ```

3. Load the modules now and at every start:

   ```console
   $ printf 'kvm_intel\nvhost_vsock\n' | sudo tee /etc/modules-load.d/boxvm.conf   # kvm_amd on AMD
   $ sudo systemctl restart systemd-modules-load
   ```

4. Check that both devices exist and that their group is `kvm`:

   ```console
   $ ls -l /dev/kvm /dev/vhost-vsock
   ```

   If `/dev/kvm` is missing, make sure `%UserProfile%\.wslconfig` does not contain
   `nestedVirtualization=false`, then run `wsl --shutdown` and try again.

5. Follow the steps at the top of this page inside WSL.

Keep projects in the Linux file system, such as `~/code`, and not under `/mnt/c`,
where file access is slow. To use the web UI, open its link in your Windows browser.
