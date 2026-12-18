// Called before the desktop build. Only Windows x64 ships this transport.
import { execFileSync } from 'node:child_process';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.platform === 'win32' && process.arch === 'x64') {
  const cwd = fileURLToPath(new URL('../../', import.meta.url));
  const options = { cwd, stdio: 'inherit', windowsHide: true };
  const target = join(cwd, 'tools', 'lynx-ab1', 'target');
  execFileSync('cargo', ['build', '--release', '--locked', '--manifest-path',
    'tools/lynx-ab1/Cargo.toml', '--target-dir', target], options);
  execFileSync('python', ['-B', 'scripts/ab1/stage.py',
    join(target, 'release', 'lynx-ab1.exe')], options);
}
