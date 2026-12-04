# PagerCtl Demo (Rust) payload

`payload.sh` runs `pagerctl-demo`, the Rust port of pagerctl.py's feature demo, on the WiFi
Pineapple Pager. It walks through eight sections: display basics, screen size and colors, the
LEDs, sound and vibration, brightness, TTF fonts, an image, and a test that waits for every
button, POWER included. GREEN (A) moves on; in the LED test, RED (B) repeats it.

## Installing

The payload directory holds:

```
pagerctl-rs/
  payload.sh
  pagerctl-demo                         static mipsel binary
  fonts/*.fatlas                        from pagerctl.py
  images/test_image.jpg{,.r565}         from pagerctl.py
  images/prewarm/test_image.jpg.284x160.r270.nbg
```

Download `pagerctl-rs-payload-mipsel-unknown-linux-musl-<version>.tar.gz` and its `.sha256` from
the [latest release](https://github.com/wowy/pagerctl-rs/releases/latest), check it and unpack
it:

```sh
shasum -a 256 -c pagerctl-rs-payload-mipsel-unknown-linux-musl-<version>.tar.gz.sha256
mkdir -p target/payload
tar -C target/payload -xzf pagerctl-rs-payload-mipsel-unknown-linux-musl-<version>.tar.gz
```

Every CI run on `main` also uploads the same tarball as its
`pagerctl-rs-payload-mipsel-unknown-linux-musl` artifact. Or build it yourself (see "Building
for the Pager" in the main README):

```sh
tools/package-payload.sh "target/$MIPS_TARGET/release/pagerctl-demo" target/payload/pagerctl-rs
```

Copy it to the Pager's user payloads, under that exact name:

```sh
scp -r target/payload/pagerctl-rs root@<pager>:/root/payloads/user/utilities/
```

Then run "PagerCtl Demo (Rust)" from the Payloads menu. `payload.sh` looks for the binary in
`/root/payloads/user/utilities/pagerctl-rs`, because the Pager runs payloads from `/tmp`.

## Differences from the Python payload

- There is nothing to install on first run: the demo is a static binary, so the `opkg` step that
  installs `python3` is gone.
- When input ends (no `/dev/input/event0`, or `PAGERCTL_FAKE=1`), each wait for a button returns
  at once and the demo runs to the end, where demo.py would wait forever. CI uses this to run the
  whole demo unattended.

Otherwise it is the same: `payload.sh` holds `UI_TAKEOVER` for the session and sets
`PAGERCTL_EXTERNAL_TAKEOVER`, so the demo doesn't take over and release the UI itself, and the
screens match demo.py's.
