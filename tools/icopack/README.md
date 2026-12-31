# icopack

A throwaway packing crate for the icon pipeline: PNGs in, one multi-image
.ico out. `dump` reads an .ico back, a PNG per entry, for eyeballing the pack.

    icopack pack assets/icon.ico small-16.png small-24.png small-32.png \
      detailed-48.png detailed-64.png detailed-256.png
    icopack dump assets/icon.ico

Not part of the rho-win32 workspace: the root `Cargo.toml` excludes this
directory, and `tools/render-icon.sh` is the only thing that builds it.
