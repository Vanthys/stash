# Changelog

## [0.2.2](https://github.com/Vanthys/stash/compare/relay-v0.2.1...relay-v0.2.2) (2027-01-01)


### Fixes

* build the relay image with Rust 1.97 ([#272](https://github.com/Vanthys/stash/issues/272)) ([72f5f48](https://github.com/Vanthys/stash/commit/72f5f4856d6384ab35c4ad99e947ac25fc84ec2d))

## [0.2.1](https://github.com/Vanthys/stash/compare/relay-v0.2.0...relay-v0.2.1) (2026-12-11)


### Features

* say when the relay rejects the passphrase ([#215](https://github.com/Vanthys/stash/issues/215)) ([adab59c](https://github.com/Vanthys/stash/commit/adab59c63275e937daf52351988040d14dbfaf89))

## [0.2.0](https://github.com/Vanthys/stash/compare/relay-v0.1.1...relay-v0.2.0) (2026-12-07)


### ⚠ BREAKING CHANGES

* encrypt attachments in chunks and stream them end to end ([#173](https://github.com/Vanthys/stash/issues/173))
* hide device ids from the relay and the LAN ([#164](https://github.com/Vanthys/stash/issues/164))
* reconcile state between devices over the relay

### Features

* check for signed updates on a stable or dev channel ([#186](https://github.com/Vanthys/stash/issues/186)) ([dce692e](https://github.com/Vanthys/stash/commit/dce692ed79c01cab822298664bccd1dcda470218))
* encrypt attachments in chunks and stream them end to end ([#173](https://github.com/Vanthys/stash/issues/173)) ([c82faea](https://github.com/Vanthys/stash/commit/c82faeabf1755dc9f1714114ef2c6fc3b11fb440))
* hide device ids from the relay and the LAN ([#164](https://github.com/Vanthys/stash/issues/164)) ([547acdc](https://github.com/Vanthys/stash/commit/547acdc3791cb8b977718b5f2a24e6152e677389))
* make relay retention, persistence and size limits configurable and report them in /health ([fce6ca1](https://github.com/Vanthys/stash/commit/fce6ca17bd036d6e3b41330e6d797fcacca01976))
* reconcile state between devices over the relay ([60b4cc5](https://github.com/Vanthys/stash/commit/60b4cc5bc64e1a2fc2f89631fb881b10e2d0f3af))
* show Rust crate licenses on the license page ([#150](https://github.com/Vanthys/stash/issues/150)) ([f00eb3b](https://github.com/Vanthys/stash/commit/f00eb3b51901ccb7619ea585fa27d0fa08ca2746))
* upload large attachments to the relay only when a device asks for them ([5bed5f6](https://github.com/Vanthys/stash/commit/5bed5f6bebe2cfa57fa641dd4cfb446a871274a9))


### Fixes

* copy the tray crate into the relay image so cargo can load the workspace ([e57d256](https://github.com/Vanthys/stash/commit/e57d2566782a3fd1922e5db5eb7781045068ea46))

## [0.1.1](https://github.com/Vanthys/stash/compare/relay-v0.1.0...relay-v0.1.1) (2026-10-31)


### Fixes

* correctness bugs found in code review ([026e4cd](https://github.com/Vanthys/stash/commit/026e4cd1e6f13885a42764b6d5f389300ea6dbac))
