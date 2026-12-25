#!/usr/bin/env bash
# Build Scriptw (written in Goose) via goosew (direct Wasm) + wtime-aot (native ELF).
#
# Usage:
#   ./build.sh                 Release build (-O2 + wtime-aot --backend x64|aarch64)
#   ./build.sh --dev           Fast dev build (-O0 + wtime-aot --baseline)
#   ./build.sh --check         Type & lifetime check only (goosew --check)
#   ./build.sh --wasm-only     Emit build/scriptw-compiler.wasm without AOT linking
#   ./build.sh --jobs N        Worker thread count for goosew and wtime-aot
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
BUILD_DIR="$ROOT/build"
CACHE_DIR="$BUILD_DIR/cache"
TOOLCHAIN_DIR="$BUILD_DIR/toolchain"

GOOSEW_VERSION="${GOOSEW_VERSION:-v2026.6-25}"
WTIME_VERSION="${WTIME_VERSION:-v0.18.52}"

MODE="release"
CHECK_ONLY=0
WASM_ONLY=0
JOBS=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dev|--fast) MODE="dev"; shift ;;
    --release) MODE="release"; shift ;;
    --check) CHECK_ONLY=1; shift ;;
    --wasm-only) WASM_ONLY=1; shift ;;
    --jobs|-j) JOBS="$2"; shift 2 ;;
    -h|--help)
      sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "build.sh: unknown option: $1" >&2
      exit 1
      ;;
  esac
done

mkdir -p "$BUILD_DIR/bin" "$CACHE_DIR" "$TOOLCHAIN_DIR"

verify_sha256() {
  local file="$1" expected="$2" actual
  [[ -z "$expected" ]] && return 0
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$file" | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$file" | awk '{print $1}')"
  else
    actual="$(python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$file")"
  fi
  if [[ "$actual" != "$expected" ]]; then
    echo "build.sh: SHA-256 mismatch for $file: got $actual, expected $expected" >&2
    exit 1
  fi
}

find_sibling_root() {
  local name="$1"
  local candidate
  for candidate in "$ROOT/../$name"; do
    if [[ -d "$candidate" ]]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
  if command -v git >/dev/null 2>&1; then
    local common_dir
    common_dir="$(git -C "$ROOT" rev-parse --git-common-dir 2>/dev/null || true)"
    if [[ -n "$common_dir" ]]; then
      local repo_root
      repo_root="$(cd "$ROOT" && cd "$common_dir/.." && pwd)"
      if [[ -d "$repo_root/../$name" ]]; then
        printf '%s\n' "$repo_root/../$name"
        return 0
      fi
    fi
  fi
  return 1
}

resolve_goosew() {
  if [[ -n "${GOOSEW_BIN:-}" && -x "$GOOSEW_BIN" ]]; then
    printf '%s\n' "$GOOSEW_BIN"
    return 0
  fi
  local sibling_root
  if sibling_root="$(find_sibling_root goose-to-wasm)"; then
    if [[ -x "$sibling_root/build/bin/goosew" ]]; then
      printf '%s\n' "$sibling_root/build/bin/goosew"
      return 0
    fi
  fi
  if command -v goosew >/dev/null 2>&1; then
    command -v goosew
    return 0
  fi

  local cache="$TOOLCHAIN_DIR/goosew-$GOOSEW_VERSION"
  if [[ -x "$cache/bin/goosew" ]]; then
    printf '%s\n' "$cache/bin/goosew"
    return 0
  fi

  local os arch asset sha=""
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os:$arch" in
    Linux:x86_64|Linux:amd64)
      asset="goose-to-wasm-${GOOSEW_VERSION}-linux-x64.tar.gz"
      [[ "$GOOSEW_VERSION" == "v2026.6-25" ]] && sha="ba5cd0b5590651c7c8708f4aad5e3de1ab466642d9e9b05a7cb65f87812c4d77"
      ;;
    Darwin:arm64|Darwin:aarch64)
      asset="goose-to-wasm-${GOOSEW_VERSION}-macos-arm64.tar.gz"
      [[ "$GOOSEW_VERSION" == "v2026.6-25" ]] && sha="d4ee83678967c5e7ed58597e8f1ca238966778c588dc7e6411cec78636e6e991"
      ;;
    Darwin:x86_64)
      asset="goose-to-wasm-${GOOSEW_VERSION}-macos-x64.tar.gz"
      [[ "$GOOSEW_VERSION" == "v2026.6-25" ]] && sha="785acec156a90a0360a27957760529909150327016b3f6cc050b06d6513a44f1"
      ;;
    *)
      echo "build.sh: unsupported platform for prebuilt goosew: $os/$arch (set GOOSEW_BIN)" >&2
      exit 1
      ;;
  esac

  local tmp
  tmp="$(mktemp -d "$TOOLCHAIN_DIR/.fetch-goosew.XXXXXX")"
  trap 'rm -rf "$tmp"' EXIT
  local url="https://github.com/mewhhaha/goose-to-wasm/releases/download/${GOOSEW_VERSION}/${asset}"
  echo "build.sh: fetching goosew ${GOOSEW_VERSION} from ${url}" >&2
  curl --fail --silent --show-error --location --retry 3 "$url" -o "$tmp/$asset"
  verify_sha256 "$tmp/$asset" "$sha"
  mkdir -p "$tmp/out"
  tar -xzf "$tmp/$asset" --strip-components=1 -C "$tmp/out"
  rm -rf "$cache"
  mv "$tmp/out" "$cache"
  rm -rf "$tmp"
  trap - EXIT
  printf '%s\n' "$cache/bin/goosew"
}

resolve_stdlib() {
  local bin="$1"
  if [[ -n "${GOOSE_STDLIB:-}" && -d "$GOOSE_STDLIB" ]]; then
    printf '%s\n' "$GOOSE_STDLIB"
    return 0
  fi
  local bin_dir
  bin_dir="$(cd "$(dirname "$bin")" && pwd)"
  local cand
  for cand in "$bin_dir/stdlib" "$bin_dir/../stdlib"; do
    if [[ -d "$cand" ]]; then
      printf '%s\n' "$cand"
      return 0
    fi
  done
  local sibling_root
  if sibling_root="$(find_sibling_root goose-to-wasm)"; then
    for cand in "$sibling_root/build/bin/stdlib" "$sibling_root/stdlib"; do
      if [[ -d "$cand" ]]; then
        printf '%s\n' "$cand"
        return 0
      fi
    done
  fi
  echo "build.sh: could not locate Goose stdlib for $bin (set GOOSE_STDLIB)" >&2
  exit 1
}

resolve_wtime_aot() {
  if [[ -n "${WTIME_AOT_BIN:-}" && -x "$WTIME_AOT_BIN" ]]; then
    printf '%s\n' "$WTIME_AOT_BIN"
    return 0
  fi
  local sibling_root
  if sibling_root="$(find_sibling_root wtime)"; then
    if [[ -x "$sibling_root/build/wtime-aot" ]]; then
      printf '%s\n' "$sibling_root/build/wtime-aot"
      return 0
    fi
  fi
  if command -v wtime-aot >/dev/null 2>&1; then
    command -v wtime-aot
    return 0
  fi

  local cache="$TOOLCHAIN_DIR/wtime-aot-$WTIME_VERSION"
  if [[ -x "$cache/wtime-aot" ]]; then
    printf '%s\n' "$cache/wtime-aot"
    return 0
  fi

  local os arch asset sha=""
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os:$arch" in
    Linux:x86_64|Linux:amd64)
      asset="wtime-aot-${WTIME_VERSION}-x86_64-unknown-linux-gnu.tar.gz"
      [[ "$WTIME_VERSION" == "v0.18.52" ]] && sha="6c2a5669b9160bdf1ce2d47b8738cf2a0e42525a3524289a272e729ba62fcd28"
      ;;
    Linux:aarch64|Linux:arm64)
      asset="wtime-aot-${WTIME_VERSION}-aarch64-unknown-linux-gnu.tar.gz"
      [[ "$WTIME_VERSION" == "v0.18.52" ]] && sha="06b29c2896be24942432ea159b652443cfd1c1ae6a11be5f896289de9198c170"
      ;;
    Darwin:arm64|Darwin:aarch64)
      asset="wtime-aot-${WTIME_VERSION}-aarch64-apple-darwin.tar.gz"
      [[ "$WTIME_VERSION" == "v0.18.52" ]] && sha="7227fb3e1c4777cef00d1b771c3d269af89c5e15f0cc204a0cf6bea4e9866228"
      ;;
    *)
      echo "build.sh: unsupported platform for prebuilt wtime-aot: $os/$arch (set WTIME_AOT_BIN)" >&2
      exit 1
      ;;
  esac

  local tmp
  tmp="$(mktemp -d "$TOOLCHAIN_DIR/.fetch-wtime.XXXXXX")"
  trap 'rm -rf "$tmp"' EXIT
  local url="https://github.com/mewhhaha/wtime/releases/download/${WTIME_VERSION}/${asset}"
  echo "build.sh: fetching wtime-aot ${WTIME_VERSION} from ${url}" >&2
  curl --fail --silent --show-error --location --retry 3 "$url" -o "$tmp/$asset"
  verify_sha256 "$tmp/$asset" "$sha"
  mkdir -p "$tmp/out"
  tar -xzf "$tmp/$asset" -C "$tmp/out"
  local found
  found="$(find "$tmp/out" -type f -name 'wtime-aot' | head -n 1)"
  if [[ -z "$found" ]]; then
    echo "build.sh: wtime-aot binary not found in archive $asset" >&2
    exit 1
  fi
  mkdir -p "$cache"
  cp "$found" "$cache/wtime-aot"
  chmod +x "$cache/wtime-aot"
  rm -rf "$tmp"
  trap - EXIT
  printf '%s\n' "$cache/wtime-aot"
}

GOOSEW="$(resolve_goosew)"
STDLIB="$(resolve_stdlib "$GOOSEW")"

if [[ "$CHECK_ONLY" == 1 ]]; then
  exec "$GOOSEW" --check --stdlib "$STDLIB" "$ROOT/src/main.goose"
fi

OPT_FLAG="-O2"
if [[ "$MODE" == "dev" ]]; then
  OPT_FLAG="-O0"
fi

GOOSE_ARGS=(
  "$ROOT/src/main.goose"
  --stdlib "$STDLIB"
  --target wasm-direct
  --wasm-bundled-host
  # Goose divides this virtual address space among compiler data regions.
  # Memory grows on demand, independently of generated JS modules. The default
  # layout gives large sources less room and reports "data region exhausted".
  --wasm-fixed-regions
  --wasm-max-pages 65535
  --cache-dir "$CACHE_DIR"
  "$OPT_FLAG"
  -o "$BUILD_DIR/scriptw-compiler.wasm"
)
if [[ -n "$JOBS" ]]; then
  GOOSE_ARGS+=(--jobs "$JOBS")
fi

t0="$(python3 -c 'import time; print(time.perf_counter())')"
"$GOOSEW" "${GOOSE_ARGS[@]}"
t1="$(python3 -c 'import time; print(time.perf_counter())')"

if [[ "$WASM_ONLY" == 1 ]]; then
  python3 -c "print(f'built scriptw-compiler.wasm in {($t1 - $t0)*1000:.1f} ms')"
  exit 0
fi

WTIME_AOT="$(resolve_wtime_aot)"
ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) AOT_BACKEND="x64" ;;
  aarch64|arm64) AOT_BACKEND="aarch64" ;;
  *)
    echo "build.sh: unsupported CPU architecture for wtime-aot: $ARCH" >&2
    exit 1
    ;;
esac

AOT_ARGS=(
  "$BUILD_DIR/scriptw-compiler.wasm"
  --backend "$AOT_BACKEND"
  -o "$BUILD_DIR/scriptw-compiler.new"
)
if [[ "$MODE" == "dev" && "$AOT_BACKEND" == "x64" ]]; then
  AOT_ARGS+=(--baseline)
fi
if [[ -n "$JOBS" ]]; then
  AOT_ARGS+=(--jobs "$JOBS")
fi

t2="$(python3 -c 'import time; print(time.perf_counter())')"
"$WTIME_AOT" "${AOT_ARGS[@]}"
mv "$BUILD_DIR/scriptw-compiler.new" "$BUILD_DIR/scriptw-compiler"
chmod +x "$BUILD_DIR/scriptw-compiler"
t3="$(python3 -c 'import time; print(time.perf_counter())')"

# Record resolved tool paths so scripts/scriptw reuses the exact same wtime-aot.
cat > "$BUILD_DIR/toolchain.env" <<EOF
GOOSEW_BIN=$GOOSEW
WTIME_AOT_BIN=$WTIME_AOT
AOT_BACKEND=$AOT_BACKEND
EOF

chmod +x "$ROOT/scripts/scriptw"
# The optional launcher only handles file transport. A host without a C
# compiler or Linux procfs can use the complete shell CLI directly.
install_cli() {
  local src="$ROOT/scripts/scriptw_launcher.c" dst="$BUILD_DIR/bin/scriptw"
  local cc="${CC:-cc}"
  if [[ ${SCRIPTW_NO_NATIVE_LAUNCHER:-0} != 1 && $OSTYPE == linux* && -e /proc/self/exe ]] && command -v "$cc" >/dev/null; then
    if [[ -x "$dst" && ! -L "$dst" && ! "$src" -nt "$dst" ]]; then return 0; fi
    if "$cc" -O2 "$src" -o "$dst.new"; then
      mv -f "$dst.new" "$dst"
      return 0
    fi
    rm -f "$dst.new"
  fi
  ln -sf "$ROOT/scripts/scriptw" "$dst"
}
install_cli

python3 -c "
g = ($t1 - $t0) * 1000
a = ($t3 - $t2) * 1000
print(f'built build/scriptw-compiler ({g:.1f} ms goosew + {a:.1f} ms wtime-aot = {g+a:.1f} ms total, mode={\"$MODE\"})')
"
