import { execFileSync, spawnSync } from 'node:child_process';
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
const seconds = 63;
const samples = rate * seconds;
const lines = {
  hook: 0.5,
  name: 3.1,
  ask: 4.7,
  steps: 12.6,
  answer: 17.4,
  local: 24.6,
  daysask: 32.9,
  days: 39.3,
  adaask: 42.4,
  ada: 45.9,
  bankask: 51.9,
  bank: 54.7,
  end: 58.7,
};

const voice = new Float32Array(samples);
const speaking = [];
for (const [name, start] of Object.entries(lines)) {
  const raw = execFileSync(
    ffmpeg,
    ['-loglevel', 'error', '-i', `voice/${name}.wav`, '-f', 'f32le', '-ac', '1', '-ar', `${rate}`, '-'],
    { maxBuffer: 1 << 26 },
  );
  const clip = new Float32Array(raw.buffer, raw.byteOffset, raw.length / 4);
  if (start * rate + clip.length > samples) throw new Error(`${name} runs past the end`);
  voice.set(clip, Math.round(start * rate));
  speaking.push([start, start + clip.length / rate]);
}

const levels = Array.from({ length: seconds * 60 + 1 }, (_, frame) => {
  const slice = voice.subarray(frame * 800, (frame + 1) * 800);
  const power = slice.reduce((sum, v) => sum + v * v, 0) / Math.max(slice.length, 1);
  return Math.min(1, Math.max(0, (10 * Math.log10(Math.max(power, 1e-10)) + 55) / 35));
});
writeFileSync('gen/levels.js', `const LEVELS = ${JSON.stringify(levels)};\n`);

const beat = 60 / 84;
const chords = [
  [220, 277.18, 329.63, 415.3],
  [185, 220, 277.18, 329.63],
  [146.83, 220, 277.18, 369.99],
  [164.81, 246.94, 329.63, 440],
];
const bar = beat * 4;
const wave = (hz, t) => Math.sin(2 * Math.PI * hz * t);
const music = (t, side) => {
  let value = 0;
  const index = Math.floor(t / bar);
  for (const k of [index - 1, index]) {
    if (k < 0) continue;
    const age = t - k * bar;
    const swell = Math.min(1, age / 0.9) * Math.min(1, Math.max(0, (bar + 0.9 - age) / 0.9));
    const chord = chords[k % chords.length];
    for (const hz of chord) value += wave(hz * (side ? 1.002 : 0.998), t) * swell * 0.16;
    value += wave(chord[0] / 2, t) * swell * 0.22;
  }
  const step = Math.floor(t / (beat / 2));
  for (const k of [step - 2, step - 1, step]) {
    if (k < 0) continue;
    const age = t - k * (beat / 2);
    const chord = chords[Math.floor(k / 8) % chords.length];
    const hz = chord[[0, 2, 1, 3, 2, 3, 1, 2][k % 8]] * 2;
    const pan = (k % 2 === side ? 1 : 0.55) * Math.min(1, age / 0.008) * Math.exp(-age * 6);
    value += (wave(hz, age) + 0.25 * wave(hz * 2, age)) * pan * 0.22;
  }
  return value;
};

const ducked = (t) =>
  speaking.reduce((gain, [from, to]) => {
    const near = Math.min(1, Math.max(0, (t - from + 0.3) / 0.3, 0), Math.max(0, (to + 0.5 - t) / 0.5));
    return Math.min(gain, 1 - 0.7 * near);
  }, 1);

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
for (let i = 0; i < samples; i++) {
  const t = i / rate;
  const fade = Math.min(1, t / 1.5, (seconds - t) / 2.5);
  const bed = ducked(t) * fade * 0.12;
  for (let side = 0; side < 2; side++) {
    const value = Math.max(-1, Math.min(1, music(t, side) * bed + voice[i] * 0.85));
    wav.writeInt16LE(Math.round(value * 32767), 44 + i * 4 + side * 2);
  }
}
writeFileSync('gen/raw.wav', wav);

const target = 'loudnorm=I=-16:TP=-1.5:LRA=11';
const measured = JSON.parse(
  spawnSync(ffmpeg, ['-i', 'gen/raw.wav', '-af', `${target}:print_format=json`, '-f', 'null', '-'], {
    encoding: 'utf8',
  }).stderr.match(/\{[^{}]*\}\s*$/)[0],
);
execFileSync(ffmpeg, [
  '-y',
  '-loglevel',
  'error',
  '-i',
  'gen/raw.wav',
  '-af',
  `${target}:linear=true:measured_I=${measured.input_i}:measured_TP=${measured.input_tp}:measured_LRA=${measured.input_lra}:measured_thresh=${measured.input_thresh}:offset=${measured.target_offset}`,
  '-ar',
  `${rate}`,
  'gen/mix.wav',
]);

const env = {
  ...process.env,
  HYPERFRAMES_NO_TELEMETRY: '1',
  HYPERFRAMES_FFMPEG_PATH: ffmpeg,
  HYPERFRAMES_FFPROBE_PATH: ffprobe,
};
const cli = join(dirname(require.resolve('hyperframes/package.json')), 'dist', 'cli.js');
const video = 'out/moonrise-promo.mp4';
execFileSync(process.execPath, [cli, 'render', '.', '--fps', '60', '--crf', '24', '--output', video], {
  stdio: 'inherit',
  env,
});
execFileSync(ffmpeg, ['-y', '-loglevel', 'error', '-ss', '62.5', '-i', video, '-frames:v', '1', 'out/moonrise-poster.png']);
