import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';

const require = createRequire(import.meta.url);
const ffmpeg = require('ffmpeg-static');
const ffprobe = require('ffprobe-static').path;
process.chdir(import.meta.dirname);
mkdirSync('gen', { recursive: true });
mkdirSync('out', { recursive: true });

const renderer = readFileSync('../app/src/app/orb/renderer.ts', 'utf8');
const shader = (name) => {
  const found = renderer.match(new RegExp(`const ${name} =\\s*[\`']([\\s\\S]*?)[\`'];`));
  if (!found) throw new Error(`${name} not found in renderer.ts`);
  return found[1];
};
writeFileSync(
  'gen/shader.js',
  `const SHADERS = ${JSON.stringify({ vertex: shader('VERTEX'), fragment: shader('FRAGMENT') })};\n`,
);
copyFileSync(require.resolve('gsap/dist/gsap.min.js'), 'gen/gsap.min.js');
copyFileSync(join(process.env.WINDIR, 'Fonts', 'SegUIVar.ttf'), 'gen/SegUIVar.ttf');

const rate = 48000;
const seconds = 17;
const samples = rate * seconds;
const wav = Buffer.alloc(44 + samples * 4);
wav.write('RIFF', 0);
wav.writeUInt32LE(wav.length - 8, 4);
wav.write('WAVEfmt ', 8);
wav.writeUInt32LE(16, 16);
wav.writeUInt16LE(1, 20);
wav.writeUInt16LE(2, 22);
wav.writeUInt32LE(rate, 24);
wav.writeUInt32LE(rate * 4, 28);
wav.writeUInt16LE(4, 32);
wav.writeUInt16LE(16, 34);
wav.write('data', 36);
wav.writeUInt32LE(samples * 4, 40);

const chord = [110, 164.81, 220, 277.18, 329.63];
for (let i = 0; i < samples; i++) {
  const t = i / rate;
  const fade = Math.min(1, t / 2, (seconds - t) / 2.5);
  for (let side = 0; side < 2; side++) {
    const value = chord.reduce((sum, hz, n) => {
      const swell = 0.7 + 0.3 * Math.sin(t * (0.35 + n * 0.11) + n + side);
      const detuned = hz * (1 + (side ? 0.0015 : -0.0015));
      return sum + (Math.sin(2 * Math.PI * detuned * t + n) * swell) / (n + 1.5);
    }, 0);
    wav.writeInt16LE(Math.round(value * fade * 0.11 * 32767), 44 + i * 4 + side * 2);
  }
}
writeFileSync('gen/bed.wav', wav);

const env = {
  ...process.env,
  HYPERFRAMES_NO_TELEMETRY: '1',
  HYPERFRAMES_FFMPEG_PATH: ffmpeg,
  HYPERFRAMES_FFPROBE_PATH: ffprobe,
};
const cli = join(dirname(require.resolve('hyperframes/package.json')), 'dist', 'cli.js');
const video = 'out/moonrise-promo.mp4';
execFileSync(process.execPath, [cli, 'render', '.', '--fps', '60', '--quality', 'high', '--output', video], {
  stdio: 'inherit',
  env,
});
execFileSync(ffmpeg, ['-y', '-loglevel', 'error', '-ss', '16.5', '-i', video, '-frames:v', '1', 'out/moonrise-poster.png']);
