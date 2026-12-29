# Ishara

A voice-first desktop agent for Windows that runs its language and speech models on your own PC. Hold a key, say what you want, and watch Ishara do it with its own cursor.

## Requirements

- Windows 11, a microphone, and about 8 GB of video memory
- [Ollama](https://ollama.com) with `qwen3.5:9b` (`ollama pull qwen3.5:9b`)
- In `%LOCALAPPDATA%\Ishara\models`: `ggml-base.en.bin` and `ggml-silero-v6.2.0.bin` from the [whisper.cpp](https://github.com/ggml-org/whisper.cpp) model repositories

## Use

| Key | Does |
|---|---|
| Hold Ctrl+Alt+Period | Listen. Release to send. |
| Ctrl+Alt+Esc | Stop everything at once |

Say "your name is Nova" (any name) to also wake it by voice, "remember that ..." to save a preference, and "forget ..." to remove one. If you move the mouse or type, Ishara waits until you stop and then carries on. The tray icon opens models, permissions, activity, settings and a setup check.

Ishara opens apps and websites, searches Google and reads back the answer, drafts Gmail messages, types and clicks in allowed apps, and hands coding tasks to Claude Code. Anything irreversible or outbound shows a preview and waits for your yes.

Searches, websites, mail and coding tasks leave your PC. Speech, planning and screen reading do not.

## Build

Needs Rust, Node 24, Visual Studio 2022 Build Tools, CMake and LLVM.

```powershell
pwsh -File scripts/installer.ps1
```

The installer is written to `target\release\bundle\nsis`. It is not code-signed, so Windows SmartScreen will warn about it.

## Documents

[Architecture](docs/ARCHITECTURE.md), [threat model](docs/THREAT_MODEL.md), [benchmarks](docs/BENCHMARK.md), [user testing](docs/USER_TESTING.md), [security policy](SECURITY.md). Licensed under [Apache-2.0](LICENSE).
