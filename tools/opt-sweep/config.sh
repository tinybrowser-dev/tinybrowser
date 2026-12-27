#!/usr/bin/env bash
set -euo pipefail
group=$1
level=$2
case "$level" in
  2|3) value=$level ;;
  s|z) value="\"$level\"" ;;
  *) echo "config.sh: unknown level $level (2, 3, s, z)" >&2; exit 2 ;;
esac
case "$group" in
  tiny-skia) crates=(tiny-skia tiny-skia-path) ;;
  png) crates=(png fdeflate simd-adler32) ;;
  image) crates=(image zune-jpeg zune-core) ;;
  quickjs) crates=(rquickjs-sys) ;;
  blur) crates=(anyrender_tiny_skia) ;;
  layout) crates=(layout) ;;
  profile)
    crates=(tiny-skia tiny-skia-path)
    printf -- '--config\nprofile.release.opt-level=%s\n' "$value"
    ;;
  *) echo "config.sh: unknown group $group (tiny-skia, png, image, quickjs, blur, layout, profile)" >&2; exit 2 ;;
esac
for crate in "${crates[@]}"; do
  printf -- '--config\nprofile.release.package.%s.opt-level=%s\n' "$crate" "$value"
done
