#!/usr/bin/env python3
"""Collect resolved package license inputs, not a claim of final linked coverage."""
import argparse
import hashlib
import json
from pathlib import Path

def collect(metadata_paths, output):
    entries = []
    blob_dir = output/'notice-inputs'
    blob_dir.mkdir(parents=True, exist_ok=True)
    for metadata_path in metadata_paths:
        data = json.loads(metadata_path.read_text(encoding='utf-8'))
        for package in data['packages']:
            directory = Path(package['manifest_path']).parent
            candidates = set()
            for pattern in ('LICENSE*', 'COPYING*', 'NOTICE*'):
                candidates.update(p for p in directory.glob(pattern) if p.is_file())
            if package.get('license_file'):
                declared = directory / package['license_file']
                if declared.is_file(): candidates.add(declared)
            texts = []
            for path in sorted(candidates):
                content = path.read_bytes()
                digest = hashlib.sha256(content).hexdigest()
                (blob_dir/digest).write_bytes(content)
                texts.append({'name':path.name, 'sha256':digest, 'artifact':'notice-inputs/'+digest})
            entries.append({'graph':metadata_path.name, 'name':package['name'], 'version':package['version'],
                            'source':package.get('source'), 'license':package.get('license'), 'texts':texts})
    result = {'note':'Resolved inputs include build and proc-macro dependencies; these records do not establish linked membership.', 'packages':entries}
    (output/'license-inputs.json').write_text(json.dumps(result,indent=2)+'\n',encoding='utf-8')
    return result

if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('metadata',nargs='+',type=Path)
    parser.add_argument('--output',required=True,type=Path)
    args = parser.parse_args()
    collect(args.metadata,args.output)
