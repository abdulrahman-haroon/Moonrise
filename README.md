<div align="center">

# 🌙 Moonrise

### Your PC can answer back.

A voice assistant for Windows that runs its speech and AI models on your own machine.<br>
Local by default: no account, no API keys, no cloud AI. Claude is an optional extra.

<img src="media/moonrise-preview.webp" alt="Moonrise hears a spoken request, runs the steps and answers, all shown under its orb" width="800">

**[⬇ Download for Windows 11](https://github.com/abdulrahman-haroon/Moonrise/releases/latest)**

</div>

---

## Just ask

> “Tokyo or Lisbon this week: which has better weather, and what is £500 in yen and in euros?”

Moonrise checks both forecasts and both exchange rates, then gives you one answer with its sources.

| You get | What it means |
|---|---|
| 🎙️ **Talk to it** | Hold a key, or give it a name like “Nova” and just call it. |
| 🧠 **Local AI** | Your speech is understood and planned on your own PC. |
| 🔗 **Several steps at once** | One request can use several tools before it answers. |
| 📚 **Shows its sources** | Weather, rates and facts say where they came from. |
| 🕒 **Works things out locally** | Dates, times and sums are calculated on your machine. |
| 🛡️ **Has firm rules** | Sending mail asks first. Banking sites are never opened. |

## What stays on your PC

```
Your voice → Speech to text → Local AI → Safety check → Tools → Answer
└──────────────────────── on your PC ────────────────────────┘
                                                        ↓
                                        Internet (only when a task needs it)
```

Speech, planning and screen reading stay local. Searches, web lookups, websites, mail and coding tasks go online.

**Optional:** turn on **Settings → Use Claude (cloud)** to have Claude plan instead of the local model. It runs through [Claude Code](https://code.claude.com/docs/en/setup), installed and signed in on your PC, so no API key is needed and usage counts against your plan. Settings shows the tokens used today and this month. Your words, saved facts and any page text, screen text or screenshot a task reads then go to Anthropic.

## This is an early version

Moonrise is young and will sometimes get things wrong. Questions that combine weather, rates, dates and facts work best. Controlling other apps with its own cursor is still experimental, and some multi-step sums and time conversions fail.

## Get started

You need Windows 11, a microphone and about 8 GB of video memory.

1. Install [Ollama](https://ollama.com), then run `ollama pull qwen3.5:9b`.
2. Download the two speech files into `%LOCALAPPDATA%\Moonrise\models`:
   [ggml-base.en.bin](https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin) and
   [ggml-silero-v6.2.0.bin](https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v6.2.0.bin).
3. Run the [installer](https://github.com/abdulrahman-haroon/Moonrise/releases/latest). It is not code-signed, so Windows SmartScreen will warn you.

## How to use it

| Do this | To |
|---|---|
| Hold **Ctrl+Alt+Period** | Talk, then release to send |
| Press **Ctrl+Alt+Esc** | Stop everything at once |
| Say “your name is Nova” | Wake it by voice (any name works) |
| Say “remember that …” | Save a preference |
| Say “forget …” | Remove one |

Models, permissions, activity and settings are in the tray icon. **Check for updates** in Settings installs new releases.

## For developers

Built with Rust, Tauri and Angular. You need Rust, Node 24, Visual Studio 2022 Build Tools, CMake and LLVM.

```powershell
pwsh -File scripts/installer.ps1
```

The installer is written to `target\release\bundle\nsis`. See the [security policy](SECURITY.md).

## Licence

[Apache-2.0](LICENSE)
