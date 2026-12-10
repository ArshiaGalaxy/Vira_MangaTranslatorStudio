<div align="center">

# 📘 Vira Translator Studio

**A complete studio for translating manhwa, manga & comics into Persian — runs on your own machine, private and unlimited.**

You feed it a PDF: text gets detected, translated to Persian, the original is inpainted away, and the Persian text is rendered on the page. Export: **PDF / ZIP / PSD**.

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)
[![Python](https://img.shields.io/badge/Python-3.10%2B-blue?logo=python&logoColor=white)](https://www.python.org/)
[![Node](https://img.shields.io/badge/Node.js-18.18%2B-green?logo=node.js&logoColor=white)](https://nodejs.org/)
[![Django](https://img.shields.io/badge/Django-5-darkgreen?logo=django&logoColor=white)](https://www.djangoproject.com/)
[![Next.js](https://img.shields.io/badge/Next.js-15-black?logo=next.js&logoColor=white)](https://nextjs.org/)

**[راهنمای فارسی / Persian Guide](README.md)**

<img src="docs/images/screenshot-landing.png" alt="Vira Translator Studio — landing page" width="900">

<sub>The Vira landing page.</sub>

</div>

---

## 🤖 What is it?

A full-stack, local-first studio for Persian manga/manhwa translation:

1. 📥 Upload an untranslated PDF, or a ZIP/CBZ chapter archive
2. 🔍 Every speech-bubble text is auto-detected (OCR)
3. 🌐 Texts are machine-translated (with an API key) or you type translations by hand
4. 🎨 The English text is inpainted away and the Persian text is rendered in its place
5. 📤 Final export with proper Persian fonts: **PDF, ZIP and PSD**

> 💡 Your images and data stay **on your own machine** (SQLite + local storage); external APIs are used only for machine translation (optional).

<img src="docs/images/screenshot-editor.png" alt="The translation studio editor" width="900">

<sub>⬆ The studio editor — move boxes, type Persian translations, style each bubble.</sub>

## ✨ Features

- 🖼 **Visual editor**: drag & move boxes, resize from corners, double-click a bubble to type the Persian translation
- 📥 **Flexible chapter import**: start from a PDF, a chapter link, or a ZIP/CBZ archive (also appendable later) — pages are ordered naturally, junk entries are skipped, and safe size limits apply
- 💎 **Full RTL UI**: Persian/English switcher, dark/light theme, Mikhak & Vazir fonts
- 🧠 **Multiple translation providers**: OpenRouter, Gemini, and Custom (any OpenAI-compatible endpoint — even local ones like LM Studio or Ollama)
- 📊 **Live progress bar**: real-time logs for Extract, Translate and Apply jobs
- 📈 **Manhwa-aware OCR**: vertical scroll pages with cross-page merging
- 📦 **Multiple exports**: rendered PDF, WebP page ZIP, layered PSD
- 🖋 **Adjustable typography**: font, size, color, alignment, live preview per block
- 💧 **Optional watermark**: stamp your own logo onto exported pages — 9-position placement, live preview, auto-burned into PDF/ZIP/PSD (and the clean ZIP)
- ⚙️ **Settings page**: provider keys, models, OCR parameters, inpainting settings

<img src="docs/images/landing-scroll.gif" alt="Vira landing page tour" width="900">

<sub>A quick tour of the landing page — from the before/after comparison to real output.</sub>

## ⚙️ Prerequisites

> 🪟 **The Windows desktop app needs none of these** — the installer bundles everything. The table below only applies to running from source (Options 1 and 2).

| Need | Minimum | Where to get it |
| --- | --- | --- |
| 🐍 Python | **3.10 – 3.12** (paddlepaddle compatible) | [python.org](https://www.python.org/downloads/) |
| 🟢 Node.js | **18.18+** | [nodejs.org](https://nodejs.org/) |
| 📦 Git (or download ZIP) | — | [git-scm.com](https://git-scm.com/) |
| 🔑 Translation API key (optional) | — | [OpenRouter](https://openrouter.ai/) or [Gemini](https://aistudio.google.com/apikey) |
| 🤖 Optional AI features | Run `install-ai.bat` on Windows | see below 👇 |

> 🪟 The desktop app targets **64-bit Windows** (32-bit Windows is not supported; running from source is currently tested on Windows). Exact device and CPU support:

| Device / OS | Status | Notes |
|---|---|---|
| Windows 10/11 64-bit (x64) | ✅ all features | supported platform |
| Windows ARM64 | ✅ via x64 emulation | slower; native build on the roadmap |
| Windows 32-bit | ⛔ | not supported |
| Linux / macOS | 🔄 source only | no desktop installer |

- **CPU:** any x64 processor. AVX is not required (faster when present). No GPU is used or needed.
- **RAM:** 8 GB recommended.
- **Disk:** installer 140 MB; AI features add about 540 MB of download and about 541 MB installed; allow ~2 GB free for working files.

## 🚀 Quick start: 0 to 100

### Option 0 — Windows desktop app 🪟 (easiest — no Python or Node needed!)

If you just want to install and use the app on Windows, you need **none** of the prerequisites below:

1. 📥 Download **`Vira_1.0.4_x64-setup.exe`** from [Releases](https://github.com/ArshiaGalaxy/Vira_MangaTranslatorStudio/releases) and run it.
2. ✔ Simple, fast install (~1 minute) — Python, Node and every library are **bundled inside the installer**; dependencies are installed **offline** (no internet needed).
3. 🔛 After installing, open **Vira** from the Start menu → press **Start** → the studio opens inside the app window itself.

> ⏱ **First run** takes about a minute (library + database setup); **every launch after that takes a few seconds**.
>
> 📁 Your data (database, images, settings) is stored safely in `%LOCALAPPDATA%\Vira Translator Studio` — it is **never removed by updates or uninstall**.
>
> 🔄 **Updates:** the app checks GitHub for new releases by itself and offers a **one-click in-app update** — you never re-download the installer manually.
>
> 🤖 AI features (auto OCR, Gemini, LaMa) are optional and install later from **inside the app** via the Install AI button (requires internet; ~410 MB total — packages + the LaMa model — resumable and SHA-verified).
>
> 🖥 Minimum requirement: 64-bit Windows 10/11. If WebView2 is missing, the installer downloads and sets it up itself (the only step that needs internet).
>
> 🛠 Want to build the installer yourself? See [desktop/README.md](desktop/README.md).

### Option 1 — Windows, one click (Core install)

1. 📥 Get the project:
   ```powershell
   git clone https://github.com/ArshiaGalaxy/Vira_MangaTranslatorStudio.git
   cd Vira_MangaTranslatorStudio
   ```
   (or download and extract the ZIP from the Releases page)
2. 🔛 Double-click **`start.bat`**. On the very first run it automatically:
   - ✔ Creates the Python virtual environment and installs core packages
   - ✔ Creates the database (migrations)
   - ✔ Installs frontend packages (`npm install`)
   - ✔ Starts both servers and opens your default browser

> ⏱ Setup time depends on your internet connection and system. The first run installs Core dependencies only; later starts should not require another large download. Then create a desktop shortcut to the same file.

### Option 2 — Standard (Linux / macOS / your own terminal)

```bash
# 1️⃣ Get the code
git clone https://github.com/ArshiaGalaxy/Vira_MangaTranslatorStudio.git
cd Vira_MangaTranslatorStudio

# 2️⃣ Backend — Django + API (port 8000)
cd backend
python3 -m venv .venv
source .venv/bin/activate           # Windows:  .venv\Scripts\activate
pip install -r requirements-core.txt
python manage.py migrate
python manage.py runserver 127.0.0.1:8000

# 3️⃣ Frontend — Next.js (port 3000) in a new terminal
cd ../frontend
npm install
npm run dev
```

🌐 Open your browser at **http://localhost:3000** — no login needed, straight to the dashboard.

### Option 3 — use it from your phone / tablet (same WiFi as the PC 📱)

The servers run on the PC; your phone only needs a browser:

- 🪟 **Desktop app (v1.0.1+):** LAN access is **built in** — open **Settings → LAN**, switch it on, and it shows the address (`http://<PC-IP>:3000`) plus a 6-digit **PIN** to enter on the phone. No scripts needed.
- 🧑‍💻 **Running from source:** connect the phone and the PC to the **same WiFi**, then double-click **`start-lan.bat`** (Windows). It starts the same servers as `start.bat` (if you never ran `start.bat`, run it first — it installs everything), opens port 3000 in the Windows firewall (one-time), and prints the URL for the phone, e.g. `http://192.168.1.42:3000`.

📱 Open that URL in the phone's browser (with the desktop app, enter the PIN too).

> ℹ️ **How it works:** only the Next.js frontend (port 3000) is shared on the network. Django keeps listening on `127.0.0.1:8000` on the laptop, and the laptop's Next server proxies all `/api` and `/media` requests to it — so no CORS configuration is needed.
>
> ⚠️ **Security:** the **desktop app** gates LAN access behind a 6-digit **PIN** (Settings → LAN) — nobody gets in without it. When running **from source**, LAN access has no PIN: **anyone** on the same WiFi can open it. Either way, use it only on a home/private network, never on a public hotspot.
>
> 🪧 If the phone can't reach the laptop, check the troubleshooting table below (WiFi client isolation is the usual culprit).
>
> 🖥 **Linux/macOS:** there is no launcher script, but it's simple: start the frontend with `npm run dev -- -H 0.0.0.0` instead of plain `npm run dev`, then open `http://<laptop-IP>:3000` on the phone (find the IP with `ipconfig` on Windows / `ip addr` or `hostname -I` on macOS/Linux).

## 🎬 0 to 100: your first real translation

| Step                          | What happens |
|-------------------------------| -- |
| 1️⃣ Projects                  |
| 2️⃣ New project               | Dashboard → drag & drop the PDF, ZIP or CBZ, pick **Manhwa** or **Manga**, create the project |
| 3️⃣ Extract                   | Hit **Extract OCR** — bubbles are detected as you go; un-tick covers/pages you don't want |
| 4️⃣ Studio                    | In the editor: move boxes, resize, **double-click = type the Persian translation**; right panel: font/size/color/alignment per block |
| 5️⃣ Auto-translate (optional) | **Auto-translate** for one page or all pages → machine translation via API |
| 6️⃣ Apply & Export            | **Apply & Export** → originals inpainted away, Persian rendered → download links for **PDF / ZIP / PSD** |
| 7️⃣ Settings                  | The Settings page edits the global engine config: keys, models, OCR params, typography |

> 📌 The project also runs **without** the heavy AI packages: you can translate manually and still export PDF/ZIP/PSD. OpenRouter/Custom API translation works in Core; automatic OCR, Gemini, and LaMa need the optional AI install 👇

## 🤖 Enabling AI features (optional)

The default `start.bat` installs only Core dependencies, so users do not need the heavy OCR/deep-learning stack just to use manual editing, Persian rendering, and PDF/ZIP/PSD export.

To enable automatic OCR, Gemini, and LaMa inpainting:

- **Windows:** after `start.bat` succeeds, run `install-ai.bat` from the project root.
- **Linux/macOS:** activate the backend virtual environment, then run from the `backend` directory:

```bash
pip install -r requirements-ai.txt
```

The optional AI installation needs about 540 MB of download and about 541 MB installed (plus temporary space). Exact size depends on the system and dependency versions.

To install all features from the beginning instead, run this from the `backend` directory:

```bash
pip install -r requirements.txt
```

Translation through OpenRouter or a custom OpenAI-compatible endpoint uses the Core dependencies. Gemini, automatic OCR, and LaMa require the optional AI dependencies.

| Tier | What you get |
| --- | --- |
| 🧱 Core (default) | Server, manual editing, Persian rendering, PDF/ZIP/PSD export, OpenRouter/Custom API translation |
| 🤖 Optional AI (`requirements-ai.txt`) | + automatic OCR, Gemini, and LaMa inpainting |

## 🔑 Environment variables

| Variable | Default | Notes |
| --- | --- | --- |
| `OPENROUTER_API_KEY` | — | OpenRouter models |
| `GEMINI_API_KEY` | — | Google Gemini |
| `CUSTOM_BASE_URL` | — | Custom provider base URL (OpenAI-compatible) |
| `CUSTOM_API_KEY` | — | Custom provider API key (optional) |
| `DJANGO_DEBUG` | `1` | When `0`, you must also set `DJANGO_SECRET_KEY` |
| `DJANGO_SECRET_KEY` | — | Django secret (required for production) |
| `DJANGO_ALLOWED_HOSTS` | — | (optional) production domains |
| `BACKEND_URL` | `http://127.0.0.1:8000` | Frontend `/api` & `/media` proxy target |

## 🧯 Troubleshooting

| Problem | Fix |
| --- | --- |
| `Port 8000 already in use` | Close the previous server window, or on Windows: `netstat -ano \| findstr :8000` then `taskkill /PID <pid> /F` |
| Browser opened but page is blank/erroring | Backend is still booting — wait a few seconds and refresh |
| Extract button errors | On Windows run `install-ai.bat`; on Linux/macOS, activate the venv, enter `backend`, then run `pip install -r requirements-ai.txt` |
| Auto-translate does nothing | Set the API key (above) and restart the backend |
| `DLL load failed` on paddleocr | Install 64-bit (x64) Python, not 32-bit |
| First page load is very slow | It's the first Next.js build — subsequent loads are fast |
| Images/files won't download | The app has no accounts, so nothing needs signing in — media files under the local `media/` folder are served to any local client. If images still fail, check the backend is running and that the project's page images were generated |
| Phone can't open the LAN URL | Both devices must be on the same WiFi **without client isolation** (guest networks usually isolate devices); make sure the firewall allows TCP 3000 (`start-lan.bat` adds the rule, but only for networks marked *Private* — if Windows shows your WiFi as *Public*, switch it to Private in Settings → Network & Internet); use the exact **IPv4 Address** of the Wi-Fi adapter from `ipconfig` (not the `169.254.x.x` one) |

## 📜 License (please read)

Released under **[MIT License](LICENSE)**:

- ✅ **Use, modify, redistribute and use commercially — all free** — do whatever you like with the code.
- 🔖 The only condition: **the copyright notice and license text must stay with the code.**
- 💌 For collaboration or any question: [open an Issue](https://github.com/ArshiaGalaxy/Vira_MangaTranslatorStudio/issues) or message me — happy to help.

## 🗺 Roadmap

- ✅ **Windows 64-bit** — installer shipped and tested
- 🔄 **Windows ARM64** — runs now under emulation; a native build is under review
- 🔜 **Linux** — on the roadmap (needs a new payload packaging for its runtime)
- 🔜 **macOS** — on the roadmap (needs Apple Developer account for signing)
- ⛔ **32-bit Windows, Android, iOS** — not supportable with the current architecture

## 👤 Author

**[Arshia](https://github.com/ArshiaGalaxy)** — creator and maintainer of Vira.

- 🐙 GitHub: [@ArshiaGalaxy](https://github.com/ArshiaGalaxy)
- ▶️ YouTube: [channel](https://www.youtube.com/channel/UCD3wLfj7OdrHL4vh7P8X8vw)

Questions, collaboration, or just want to see what else I build — reach me there.

## 🤝 Contributing

Contributions are welcome and simple — please read [CONTRIBUTING.md](CONTRIBUTING.md) first (it's short), open an Issue, and send a Pull Request once we've aligned.

---

<div align="center">

Built with ❤️ for the Persian-speaking community — by **[Arshia](https://github.com/ArshiaGalaxy)** ([GitHub](https://github.com/ArshiaGalaxy) · [YouTube](https://www.youtube.com/channel/UCD3wLfj7OdrHL4vh7P8X8vw))

⭐ If this helps you, give the project a **Star** — it really motivates!

</div>
