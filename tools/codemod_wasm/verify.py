#!/usr/bin/env python3
"""Compare CI-built Wasm and check known notice gaps; never alter tracked inputs."""
import argparse
import hashlib
import json
import pathlib
import subprocess
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[2]
ARTIFACTS = {
    'luau_host.wasm': 'crates/fnv-codemod/assets/luau_host.wasm',
    'scope_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v02/scope_fixture.wasm',
    'p2a_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v02-p2a/p2a_fixture.wasm',
    'p2b_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v02-p2b/p2b_fixture.wasm',
    'p2b1_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v02-p2b1/p2b1_fixture.wasm',
    'p2c_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v02-p2c/p2c_fixture.wasm',
    'p2c1_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v02-p2c1/p2c1_fixture.wasm',
    'p2d_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v02-p2d/p2d_fixture.wasm',
    'p3a_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v03-p3a/p3a_fixture.wasm',
    'p3b_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v03-p3b/p3b_fixture.wasm',
    'p3c_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v03-p3c/p3c_fixture.wasm',
    'p4_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v03-p4/p4_fixture.wasm',
    'p5_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v03-p5/p5_fixture.wasm',
    'p6_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v03-p6/p6_fixture.wasm',
    'p8_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v03-p8/p8_fixture.wasm',
    'm1_fixture.wasm': 'crates/fnv-codemod/tests/fixtures/rust-sdk-v04-m1/m1_fixture.wasm',
    'motion_bench.wasm': 'crates/fnv-codemod/tests/fixtures/motion-bench/motion_bench.wasm',
    'cape-test-component.wasm': 'examples/codemods/cape/test-component.wasm',
}
FOLDHASH_ARCHIVE_SHA = '77ce24cb58228fbb8aa041425bb1050850ac19177686ea6e0f41a70416f56fdb'
FOLDHASH_LICENSE_SHA = 'b1181a40b2a7b25cf66fd01481713bc1005df082c53ef73e851e55071b102744'
LLVM_EXCEPTION_SHA = 'a07fa5b05f60c6fc22d8fbae191bcf99833fe801dea298946f740e9e555c8bcb'
WASI_LICENSE_SHA = '268872b9816f90fd8e85db5a28d33f8150ebb8dd016653fb39ef1f94f2686bc5'

def sha(data):
    return hashlib.sha256(data).hexdigest()

def compare(expected, actual):
    return {'tracked_sha256': sha(expected), 'built_sha256': sha(actual), 'identical': expected == actual}

def check_notice(notice, lock, license_bytes, exception_bytes, linked_wasi_license=b''):
    packages = tomllib.loads(lock)['package']
    fold = [p for p in packages if p['name'] == 'foldhash' and p['version'] == '0.2.0']
    return {
        'foldhash_lock_checksum': len(fold) == 1 and fold[0].get('checksum') == FOLDHASH_ARCHIVE_SHA,
        'foldhash_source_license_hash': sha(license_bytes) == FOLDHASH_LICENSE_SHA,
        'foldhash_notice_and_full_text': b'foldhash' in notice.lower() and license_bytes.replace(b'\r\n', b'\n').strip() in notice.replace(b'\r\n', b'\n'),
        'llvm_exception_source_hash': sha(exception_bytes) == LLVM_EXCEPTION_SHA,
        'llvm_exception_full_text': (exception_bytes.replace(b'\r\n', b'\n').strip() in notice.replace(b'\r\n', b'\n') or
            (b'(script-host-licenses/wasi-LICENSE-APACHE-LLVM)' in notice and
             sha(linked_wasi_license) == WASI_LICENSE_SHA and exception_bytes.strip() in linked_wasi_license)),
    }

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--built', required=True, type=pathlib.Path)
    parser.add_argument('--foldhash-license', required=True, type=pathlib.Path)
    parser.add_argument('--report', required=True, type=pathlib.Path)
    args = parser.parse_args()
    report = {'artifacts': {}, 'unknown_tracked_wasm': [], 'notice_checks': {}, 'limitations': [
        'Resolution and notice checks do not establish complete linked-code attribution.',
        'CI rebuild output is proposed evidence, not an automatic replacement of tracked Wasm.',
    ]}
    ok = True
    for built, tracked in ARTIFACTS.items():
        try:
            report['artifacts'][tracked] = compare((ROOT / tracked).read_bytes(), (args.built / built).read_bytes())
            ok &= report['artifacts'][tracked]['identical']
        except OSError as error:
            report['artifacts'][tracked] = {'error': str(error)}
            ok = False
    files = subprocess.check_output(['git', '-C', str(ROOT), 'ls-files', '-z']).split(b'\0')
    known = set(ARTIFACTS.values())
    report['unknown_tracked_wasm'] = sorted(p.decode() for p in files if p.endswith(b'.wasm') and p.decode() not in known)
    ok &= not report['unknown_tracked_wasm']
    try:
        linked = ROOT/'crates/fnv-codemod/assets/script-host-licenses/wasi-LICENSE-APACHE-LLVM'
        report['notice_checks'] = check_notice(
            (ROOT/'crates/fnv-codemod/assets/SCRIPT-HOST-NOTICES.md').read_bytes(),
            (ROOT/'crates/fnv-codemod/luau-host/Cargo.lock').read_text(encoding='utf-8'),
            args.foldhash_license.read_bytes(),
            (ROOT/'tools/codemod_wasm/llvm-exception.txt').read_bytes(),
            linked.read_bytes() if linked.is_file() else b'')
        ok &= all(report['notice_checks'].values())
    except (OSError, ValueError, KeyError) as error:
        report['notice_checks'] = {'error': str(error)}
        ok = False
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(report, indent=2)+'\n', encoding='utf-8')
    print(json.dumps(report, indent=2))
    return 0 if ok else 1

if __name__ == '__main__':
    raise SystemExit(main())
