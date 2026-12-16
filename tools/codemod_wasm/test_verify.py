import importlib.util
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = pathlib.Path(__file__).resolve().parent
def load(name):
    spec = importlib.util.spec_from_file_location(name, HERE / (name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

changes = load('changes')
verify = load('verify')
license_inputs = load('license_inputs')

class Controls(unittest.TestCase):
    def test_paths_trigger_guests_toolchain_fixtures_and_workflow(self):
        for path in ['crates/fnv-codemod/luau-host/src/lib.rs', 'crates/nvforever-codemod/wit-v02/world.wit',
                     'crates/fnv-codemod/tests/fixtures/new/Cargo.lock', 'new/guest.wasm', 'rust-toolchain.toml',
                     '.github/workflows/ci.yml', 'tools/codemod_wasm/build.sh', 'examples/codemods/cape/test-component.wasm']:
            self.assertTrue(changes.relevant(path), path)
        for path in ['engine/nvforever/src/main.rs', 'docs/readme.md', 'examples/codemods/bounty/README.md', 'examples/codemods/bounty/kiosk.glb']:
            self.assertFalse(changes.relevant(path), path)

    def test_rename_out_of_watched_directory_is_a_deletion(self):
        workflow = (HERE.parent.parent/'.github/workflows/ci.yml').read_text(encoding='utf-8')
        self.assertIn('git diff --no-renames --name-only -z "$base" HEAD', workflow)
        self.assertIn('needs: [changes, core, engine, engine-game-tests, engine-play-tests, engine-clippy, windows-clippy, windows-play-tests, tools]', workflow)
        self.assertNotIn('codemod-wasm', workflow.split('needs: [changes, core')[1].split('\n')[0])
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            def git(*args):
                return subprocess.check_output(['git', '-C', str(root), *args], stderr=subprocess.DEVNULL)
            git('init', '-q')
            watched = root/'crates/fnv-codemod/luau-host/src/guest.rs'
            watched.parent.mkdir(parents=True)
            watched.write_text('guest source\n', encoding='utf-8')
            git('add', '.')
            git('-c','commit.gpgsign=false','-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','base')
            moved = root/'unrelated/guest.rs'
            moved.parent.mkdir()
            watched.rename(moved)
            git('add', '-A')
            paths = git('diff', '--cached', '--no-renames', '--name-only', '-z').decode().split('\0')
            self.assertIn('crates/fnv-codemod/luau-host/src/guest.rs', paths)
            self.assertTrue(any(changes.relevant(path) for path in paths))

    @unittest.skipUnless(shutil.which('bash'), 'bash required for shell control')
    def test_large_changed_list_does_not_hide_code_under_pipefail(self):
        workflow = (HERE.parent.parent/'.github/workflows/ci.yml').read_text(encoding='utf-8')
        condition = next(line.strip() for line in workflow.splitlines() if line.strip().startswith("if grep -qvE '^docs/"))
        script = 'set -euo pipefail\nchanged=$(cat)\n' + condition + '\necho true\nelse\necho false\nfi\n'
        large = 'crates/fnv/src/lib.rs\n' + ('docs/a-long-entry.md\n' * 20000)
        result = subprocess.run(['bash','-c',script], input=large, text=True, capture_output=True, check=True)
        self.assertEqual(result.stdout.strip(), 'true')
        result = subprocess.run(['bash','-c',script], input='docs/a.md\n', text=True, capture_output=True, check=True)
        self.assertEqual(result.stdout.strip(), 'false')

    def test_bytes_compare_fails_on_drift(self):
        self.assertTrue(verify.compare(b'wasm', b'wasm')['identical'])
        self.assertFalse(verify.compare(b'wasm', b'wasM')['identical'])

    def test_cut2_fixtures_and_cape_are_explicitly_mapped(self):
        for suffix in ('p2a', 'p2b', 'p2b1', 'p2c', 'p2c1', 'p2d'):
            self.assertEqual(verify.ARTIFACTS[suffix + '_fixture.wasm'],
                             'crates/fnv-codemod/tests/fixtures/rust-sdk-v02-' + suffix + '/' + suffix + '_fixture.wasm')
        self.assertEqual(verify.ARTIFACTS['cape-test-component.wasm'], 'examples/codemods/cape/test-component.wasm')
        build = (HERE/'build.sh').read_text(encoding='utf-8')
        self.assertIn('for suffix in p2a p2b p2b1 p2c p2c1 p2d; do', build)
        self.assertIn('CARGO_PROFILE_RELEASE_STRIP=symbols cargo build', build)

    def test_api_04_fixtures_are_explicitly_mapped(self):
        self.assertEqual(verify.ARTIFACTS['m1_fixture.wasm'], 'crates/fnv-codemod/tests/fixtures/rust-sdk-v04-m1/m1_fixture.wasm')
        self.assertEqual(verify.ARTIFACTS['motion_bench.wasm'], 'crates/fnv-codemod/tests/fixtures/motion-bench/motion_bench.wasm')
        build = (HERE/'build.sh').read_text(encoding='utf-8')
        self.assertIn('"rust-sdk-v04-m1 rust_sdk_v04_m1_fixture m1_fixture"', build)
        self.assertIn('"motion-bench motion_bench_fixture motion_bench"', build)

    def test_notice_mapping_rejects_missing_terms_and_bad_source(self):
        lock = '[[package]]\nname="foldhash"\nversion="0.2.0"\nchecksum="' + verify.FOLDHASH_ARCHIVE_SHA + '"\n'
        result = verify.check_notice(b'no terms', lock, b'not the license', b'not the exception')
        self.assertTrue(result['foldhash_lock_checksum'])
        self.assertFalse(result['foldhash_source_license_hash'])
        self.assertFalse(result['foldhash_notice_and_full_text'])
        self.assertFalse(result['llvm_exception_full_text'])

    def test_notice_mapping_accepts_complete_verified_fixture(self):
        lock = '[[package]]\nname="foldhash"\nversion="0.2.0"\nchecksum="' + verify.FOLDHASH_ARCHIVE_SHA + '"\n'
        license_bytes = b'test license text'
        exception = b'example LLVM exception'
        notice = b'foldhash\n' + license_bytes + b'\n' + exception
        with patch.object(verify, 'FOLDHASH_LICENSE_SHA', verify.sha(license_bytes)), patch.object(verify, 'LLVM_EXCEPTION_SHA', verify.sha(exception)):
            self.assertTrue(all(verify.check_notice(notice, lock, license_bytes, exception).values()))
            linked = b'apache license\n' + exception
            link_notice = b'foldhash\n' + license_bytes + b'\n(script-host-licenses/wasi-LICENSE-APACHE-LLVM)'
            with patch.object(verify, 'WASI_LICENSE_SHA', verify.sha(linked)):
                self.assertTrue(all(verify.check_notice(link_notice, lock, license_bytes, exception, linked).values()))
                self.assertFalse(verify.check_notice(link_notice, lock, license_bytes, exception, b'wrong')['llvm_exception_full_text'])

    def test_verifier_end_to_end_success_drift_and_unknown_fixture(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            tracked = 'crates/fnv-codemod/assets/luau_host.wasm'
            for path, content in {
                tracked: b'good-wasm',
                'crates/fnv-codemod/assets/SCRIPT-HOST-NOTICES.md': b'foldhash\nlicense\nexception',
                'crates/fnv-codemod/luau-host/Cargo.lock': ('[[package]]\nname="foldhash"\nversion="0.2.0"\nchecksum="' + verify.FOLDHASH_ARCHIVE_SHA + '"\n').encode(),
                'tools/codemod_wasm/llvm-exception.txt': b'exception',
                'crates/fnv-codemod/assets/script-host-licenses/wasi-LICENSE-APACHE-LLVM': b'linked license',
                'output/luau_host.wasm': b'good-wasm', 'fold-license': b'license',
            }.items():
                dest = root/path
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(content)
            args = ['verify.py', '--built', str(root/'output'), '--foldhash-license', str(root/'fold-license'), '--report', str(root/'report.json')]
            with patch.object(verify, 'ROOT', root), patch.object(verify, 'ARTIFACTS', {'luau_host.wasm': tracked}), \
                 patch.object(verify, 'FOLDHASH_LICENSE_SHA', verify.sha(b'license')), patch.object(verify, 'LLVM_EXCEPTION_SHA', verify.sha(b'exception')), \
                 patch.object(sys, 'argv', args), patch.object(verify.subprocess, 'check_output', return_value=tracked.encode()+b'\0'):
                self.assertEqual(verify.main(), 0)
                (root/'output/luau_host.wasm').write_bytes(b'drift')
                self.assertEqual(verify.main(), 1)
                (root/'output/luau_host.wasm').write_bytes(b'good-wasm')
                with patch.object(verify.subprocess, 'check_output', return_value=tracked.encode()+b'\0crates/fnv-codemod/tests/fixtures/new/unknown.wasm\0'):
                    self.assertEqual(verify.main(), 1)

    def test_license_inputs_are_attributed_but_not_claimed_linked(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            crate = root/'crate'
            crate.mkdir()
            (crate/'LICENSE').write_bytes(b'license text')
            metadata = root/'guest-metadata.json'
            metadata.write_text('{"packages":[{"name":"demo","version":"1.0.0","manifest_path":' +
                                json.dumps(str(crate/'Cargo.toml')) + ',"license":"MIT","source":null}]}', encoding='utf-8')
            out = root/'out'
            result = license_inputs.collect([metadata], out)
            item = result['packages'][0]
            self.assertEqual(item['name'], 'demo')
            self.assertEqual((out/item['texts'][0]['artifact']).read_bytes(), b'license text')
            self.assertIn('do not establish linked', result['note'])

if __name__ == '__main__':
    unittest.main()
