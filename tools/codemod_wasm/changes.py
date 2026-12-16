#!/usr/bin/env python3
"""Select the Wasm verifier from NUL-delimited changed repository paths."""
import sys

def relevant(path):
    exact = {'.github/workflows/ci.yml', '.cargo/config', '.cargo/config.toml', 'rust-toolchain', 'rust-toolchain.toml', 'Cargo.toml', 'Cargo.lock', 'deny.toml'}
    prefixes = ('tools/codemod_wasm/', 'crates/fnv-codemod/luau-host/',
                'crates/fnv-codemod/tests/fixtures/', 'crates/fnv-codemod/assets/',
                'crates/nvforever-codemod/', 'schemas/codemod/')
    example_guest = path.startswith('examples/codemods/') and (path.endswith(('.rs', '.wasm', '.wit')) or path.rsplit('/', 1)[-1] in ('Cargo.toml', 'Cargo.lock'))
    return path in exact or path.startswith(prefixes) or example_guest or path.endswith(('.wasm', '.wit'))

if __name__ == '__main__':
    paths = [p.decode('utf-8', 'surrogateescape') for p in sys.stdin.buffer.read().split(b'\0') if p]
    print('true' if any(map(relevant, paths)) else 'false')
