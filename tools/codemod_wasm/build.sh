#!/usr/bin/env bash
set -euo pipefail
# Called by the Wasm CI job with its verified SDK and an empty runner temp directory.
: "${WASI_SDK_PATH:?}" "${RUNNER_TEMP:?}" "${GITHUB_WORKSPACE:?}"
cd "$GITHUB_WORKSPACE"
out="$RUNNER_TEMP/codemod-wasm-output"
mkdir -p "$out"
export CARGO_INCREMENTAL=0
export CARGO_PROFILE_RELEASE_DEBUG=0
export RUSTC_WRAPPER= RUSTC_WORKSPACE_WRAPPER=
export CC_ENABLE_DEBUG_OUTPUT=1
export WASI_SDK="$WASI_SDK_PATH"
export CC_wasm32_wasip2="$WASI_SDK_PATH/bin/wasm32-wasip2-clang"
export CXX_wasm32_wasip2="$WASI_SDK_PATH/bin/wasm32-wasip2-clang++"
export AR_wasm32_wasip2="$WASI_SDK_PATH/bin/llvm-ar"
export CXXSTDLIB_wasm32_wasip2=c++ CXXSTDLIB=c++
build_failed=0
registry="${CARGO_HOME:-$HOME/.cargo}/registry/src"
prefix="-ffile-prefix-map=$registry=/cargo-registry -fmacro-prefix-map=$registry=/cargo-registry -ffile-prefix-map=$GITHUB_WORKSPACE=/nvf-src -fmacro-prefix-map=$GITHUB_WORKSPACE=/nvf-src"
base_flags="--remap-path-prefix=$registry=/cargo-registry --remap-path-prefix=$GITHUB_WORKSPACE=/nvf-src"
{
  git rev-parse HEAD HEAD^{tree}
  rustc -Vv; cargo -Vv; rustup show active-toolchain
  rustup target list --installed
  printf 'runner_image=%s image_version=%s\n' "${ImageOS:-unknown}" "${ImageVersion:-unknown}"
  printf 'wasi_sdk_archive_sha256=%s\n' "${WASI_SDK_SHA256:?}"
  cat /etc/os-release
  cat "$WASI_SDK_PATH/VERSION"
  sha256sum "$CC_wasm32_wasip2" "$CXX_wasm32_wasip2" "$AR_wasm32_wasip2"
  "$CC_wasm32_wasip2" --version
  "$CXX_wasm32_wasip2" --version
  "$AR_wasm32_wasip2" --version
  printf 'CFLAGS=%s\nRUSTFLAGS=%s\n' "$prefix" "$base_flags"
  find "$WASI_SDK_PATH/share/wasi-sysroot/lib/wasm32-wasip2" -type f -name '*.a' -print0 | sort -z | xargs -0 -r sha256sum
  sha256sum crates/fnv-codemod/luau-host/Cargo.lock crates/fnv-codemod/tests/fixtures/rust-sdk-v02/Cargo.lock
  sha256sum crates/fnv-codemod/tests/fixtures/rust-sdk-v02-p2{a,b,b1,c,c1,d}/Cargo.lock crates/fnv-codemod/tests/fixtures/rust-sdk-v03-{p3a,p3b,p3c,p4,p5,p6,p8}/Cargo.lock crates/fnv-codemod/tests/fixtures/{rust-sdk-v04-m1,motion-bench}/Cargo.lock examples/codemods/cape/Cargo.lock
  find crates/nvforever-codemod schemas/codemod -name '*.wit' -type f -print0 | sort -z | xargs -0 sha256sum
  printf 'target=wasm32-wasip2 profile=release locked=true incremental=0\nrepo_remap=/nvf-src registry_remap=/cargo-registry\n'
} > "$out/build-info.txt"
for guest in luau-host; do
  cargo metadata --manifest-path "crates/fnv-codemod/$guest/Cargo.toml" --locked --format-version 1 --filter-platform wasm32-wasip2 > "$out/$guest-metadata.json"
  cargo tree --manifest-path "crates/fnv-codemod/$guest/Cargo.toml" --locked --target wasm32-wasip2 --edges normal,build > "$out/$guest-tree.txt"
done
cargo metadata --manifest-path crates/fnv-codemod/tests/fixtures/rust-sdk-v02/Cargo.toml --locked --format-version 1 --filter-platform wasm32-wasip2 > "$out/scope-fixture-metadata.json"
for suffix in p2a p2b p2b1 p2c p2c1 p2d; do
  cargo metadata --manifest-path "crates/fnv-codemod/tests/fixtures/rust-sdk-v02-$suffix/Cargo.toml" --locked --format-version 1 --filter-platform wasm32-wasip2 > "$out/$suffix-fixture-metadata.json"
done
for suffix in p3a p3b p3c p4 p5 p6 p8; do
  cargo metadata --manifest-path "crates/fnv-codemod/tests/fixtures/rust-sdk-v03-$suffix/Cargo.toml" --locked --format-version 1 --filter-platform wasm32-wasip2 > "$out/$suffix-fixture-metadata.json"
done
for dir in rust-sdk-v04-m1 motion-bench; do
  cargo metadata --manifest-path "crates/fnv-codemod/tests/fixtures/$dir/Cargo.toml" --locked --format-version 1 --filter-platform wasm32-wasip2 > "$out/$dir-fixture-metadata.json"
done
cargo metadata --manifest-path examples/codemods/cape/Cargo.toml --locked --format-version 1 --filter-platform wasm32-wasip2 > "$out/cape-fixture-metadata.json"
python3 tools/codemod_wasm/license_inputs.py "$out"/*-metadata.json --output "$out"

export CARGO_TARGET_DIR="$RUNNER_TEMP/codemod-wasm-luau"
export LUAU_CXXFLAGS="-fexceptions -fwasm-exceptions -mllvm -wasm-use-legacy-eh=false $prefix"
export CFLAGS_wasm32_wasip2="-fwasm-exceptions -mllvm -wasm-use-legacy-eh=false $prefix"
export CXXFLAGS_wasm32_wasip2="$LUAU_CXXFLAGS"
export RUSTFLAGS="$base_flags -L native=$WASI_SDK_PATH/share/wasi-sysroot/lib/wasm32-wasip2/eh -L native=$WASI_SDK_PATH/share/wasi-sysroot/lib/wasm32-wasip2 -l static=c++abi -l static=unwind"
printf 'luau_CFLAGS=%s\nluau_CXXFLAGS=%s\nluau_RUSTFLAGS=%s\n' "$CFLAGS_wasm32_wasip2" "$LUAU_CXXFLAGS" "$RUSTFLAGS" >> "$out/build-info.txt"
if cargo build -vv --manifest-path crates/fnv-codemod/luau-host/Cargo.toml --target wasm32-wasip2 --release --locked 2>&1 | tee "$out/luau-build.log"; then
  cp "$CARGO_TARGET_DIR/wasm32-wasip2/release/nvforever_luau_host.wasm" "$out/luau_host.wasm"
else
  build_failed=1
fi

export CARGO_TARGET_DIR="$RUNNER_TEMP/codemod-wasm-fixture"
unset LUAU_CXXFLAGS CXXFLAGS_wasm32_wasip2 CFLAGS_wasm32_wasip2
export RUSTFLAGS="$base_flags"
if cargo build -vv --manifest-path crates/fnv-codemod/tests/fixtures/rust-sdk-v02/Cargo.toml --target wasm32-wasip2 --release --locked 2>&1 | tee "$out/fixture-build.log"; then
  cp "$CARGO_TARGET_DIR/wasm32-wasip2/release/rust_sdk_v02_fixture.wasm" "$out/scope_fixture.wasm"
else
  build_failed=1
fi
for suffix in p2a p2b p2b1 p2c p2c1 p2d; do
  export CARGO_TARGET_DIR="$RUNNER_TEMP/codemod-wasm-$suffix"
  if cargo build -vv --manifest-path "crates/fnv-codemod/tests/fixtures/rust-sdk-v02-$suffix/Cargo.toml" --target wasm32-wasip2 --release --locked 2>&1 | tee "$out/$suffix-build.log"; then
    cp "$CARGO_TARGET_DIR/wasm32-wasip2/release/rust_sdk_v02_${suffix}_fixture.wasm" "$out/${suffix}_fixture.wasm"
  else
    build_failed=1
  fi
done
for suffix in p3a p3b p3c p4 p5 p6 p8; do
  export CARGO_TARGET_DIR="$RUNNER_TEMP/codemod-wasm-$suffix"
  if cargo build -vv --manifest-path "crates/fnv-codemod/tests/fixtures/rust-sdk-v03-$suffix/Cargo.toml" --target wasm32-wasip2 --release --locked 2>&1 | tee "$out/$suffix-build.log"; then
    cp "$CARGO_TARGET_DIR/wasm32-wasip2/release/rust_sdk_v03_${suffix}_fixture.wasm" "$out/${suffix}_fixture.wasm"
  else
    build_failed=1
  fi
done
# API 0.4 fixtures: directory, Cargo's output name, tracked name.
for spec in "rust-sdk-v04-m1 rust_sdk_v04_m1_fixture m1_fixture" "motion-bench motion_bench_fixture motion_bench"; do
  read -r dir crate name <<< "$spec"
  export CARGO_TARGET_DIR="$RUNNER_TEMP/codemod-wasm-$dir"
  if cargo build -vv --manifest-path "crates/fnv-codemod/tests/fixtures/$dir/Cargo.toml" --target wasm32-wasip2 --release --locked 2>&1 | tee "$out/$dir-build.log"; then
    cp "$CARGO_TARGET_DIR/wasm32-wasip2/release/$crate.wasm" "$out/$name.wasm"
  else
    build_failed=1
  fi
done
export CARGO_TARGET_DIR="$RUNNER_TEMP/codemod-wasm-cape"
if CARGO_PROFILE_RELEASE_STRIP=symbols cargo build -vv --manifest-path examples/codemods/cape/Cargo.toml --target wasm32-wasip2 --release --locked 2>&1 | tee "$out/cape-build.log"; then
  cp "$CARGO_TARGET_DIR/wasm32-wasip2/release/cape.wasm" "$out/cape-test-component.wasm"
else
  build_failed=1
fi
find "$out" -maxdepth 1 -type f -name '*.wasm' -print0 | sort -z | xargs -0 -r sha256sum >> "$out/build-info.txt"
exit "$build_failed"
