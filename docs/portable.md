# Портативный GlitchBox для Windows x64

[Запуск](../README.md#запуск-из-архива) · [Справочник Make](../makefile.md) · [Сборщик](../scripts/build_portable.py)

Один ZIP содержит редактор и CLI. Для приведённой конфигурации ориентир - 194 МиБ в ZIP и 487 МиБ после распаковки. Размер зависит от сборки FFmpeg. Пользователю нужна Windows x64 с поддержкой DirectX и рабочим драйвером OpenGL. Для звука требуется устройство воспроизведения.

## Состав архива

В корне ZIP одна папка `GlitchBox/`. Сохраняйте структуру при распаковке.

| Файлы внутри GlitchBox | Назначение |
|---|---|
| `GlitchBox.exe` | Редактор. Иконка встроена в EXE |
| `glitchbox-cli.exe` | Генерация, вставки в паузы, сравнение и страница просмотра |
| `ffmpeg.exe`, `ffprobe.exe` | Декодирование, фильтры, кодирование и чтение временных меток |
| `DirectML.dll` | Зависимость используемой сборки ONNX Runtime |
| `msvcp140.dll`, `msvcp140_1.dll`, `vcruntime140.dll`, `vcruntime140_1.dll` | Библиотеки Microsoft Visual C++ x64 |
| `models/offline.onnx`, `models/silero-vad-6.3-sequence.onnx` | Общие внешние модели для GUI и CLI |
| `README.txt`, `docs/editor.md`, `docs/cli.md` | Быстрый старт и полные инструкции |
| `licenses/` | Сведения о компонентах, тексты лицензий, уведомления и отчёт о покрытии зависимостей Rust |
| `manifest.json` | Версия, целевая платформа, ревизия Git, признак локальных изменений, версии инструментов и SHA-256 всех остальных файлов |

В архив не входят исходники программы, компиляторы, Python, отладочные PDB, ffplay, образцы видео, проекты, настройки, токены и рабочие каталоги Git. Отдельная onnxruntime.dll для этой сборки не требуется. Контрольная сумма всего ZIP хранится в соседнем файле `.zip.sha256`.

## Данные пользователя

Портативная сборка с признаком Cargo `portable` берёт обе модели и обе утилиты из своей папки. Она не читает историю обычной версии и не зависит от `GLITCHBOX_MODELS` на чужом компьютере. При работе с проектами рядом с EXE появляются `data/recent.json` и `data/export-names.json`. Они содержат пути и имена файлов. Выбирайте папку с правом записи и не передавайте свою рабочую папку целиком. Рендер использует системную папку TEMP. При сохранении проекта или MP4 временный файл создаётся рядом с назначением.

Обычный запуск из исходников сохраняет историю в `%LOCALAPPDATA%\GlitchBox`. Скрипт [build-studio.ps1](../build-studio.ps1) оставлен для локальной сборки GUI в папку. Он не создаёт полный ZIP, не добавляет CLI и не комплектует все DLL.

## Модели

Файлы не хранятся в Git. Поместите их в `GLITCHBOX_MODELS` или в соседний каталог `../CartoonLipSync/models`. Для сборщика важны имя и совпадение SHA-256, а не место скачивания.

- [LipSync 2D offline FP32](https://huggingface.co/Lumonopolis/lipsync-2d/resolve/ab2160dd6fbb0886c6adee1d1fae6ef0d524ca8f/onnx/lipsync_student_offline_fp32.onnx) сохраните как `offline.onnx`. SHA-256 `68d62f6a738ec41ce09b5caeed7fe947ef01bc45d328641f696266c22a38952f`.
- [Silero VAD 6.3](https://raw.githubusercontent.com/snakers4/silero-vad/63d4a2a7bfce8cd9bb39ed8fa0afcb5236d73e01/src/silero_vad/data/silero_vad_16k_sequence.onnx) сохраните как `silero-vad-6.3-sequence.onnx`. SHA-256 `b8918bcf4e9e13870dd43a6eda22ab4faaa0afcb22b9c7cd6bc85900d30cffca`.

## Сборка

Нужны Git, Python 3.10+, GNU Make, PowerShell, Rust с целью x86_64-pc-windows-msvc, Windows SDK, Visual Studio Build Tools с Visual C++ x64 Redist и статическая сборка [Gyan FFmpeg](https://www.gyan.dev/ffmpeg/builds/). Оставьте ffmpeg.exe и ffprobe.exe вместе в bin, LICENSE и README.txt - уровнем выше. Сборщик проверяет установку ffmpeg-full из Chocolatey, затем PATH. Указывайте полный путь к настоящему ffmpeg.exe, если в PATH только ярлык Chocolatey.

```powershell
$env:GLITCHBOX_FFMPEG = "C:\ffmpeg\bin\ffmpeg.exe"
$env:GLITCHBOX_MODELS = "C:\Models\GlitchBox"
make check
make portable
```

- По умолчанию файлы сборки и временная распаковка находятся в `target/portable`. Переменная `GLITCHBOX_BUILD_DIR` позволяет вынести их на другой диск. Нужен запас места на компиляцию, комплект и его проверочную копию.
- Для ручного выбора библиотек Visual C++ задайте `GLITCHBOX_CRT_DIR` с путём к папке x64/Microsoft.VC*.CRT в VC/Redist. По умолчанию сборщик использует vswhere.
- Результат - `outputs/releases/GlitchBox-<версия>-win64.zip` и файл с суффиксом `.sha256`. Для повторного прогона укажите новую папку в `GLITCHBOX_RELEASE_DIR`. Существующие архивы не заменяются. При первом запуске сборщика Cargo может понадобиться сеть.
- Проверяйте хеш скачанного ZIP командой `Get-FileHash -Algorithm SHA256 <путь-к-архиву>`. Сравните с первым полем файла .sha256.

## Проверки

Сборщик собирает обе программы из Cargo.lock, проверяет две модели и DirectML, копирует только заданные файлы и собирает уведомления для пакетов Windows x64. Если каких-то текстов нет, сборка останавливается. Для пакетов с общей лицензией workspace используются [проверенные соответствия ревизий](../licenses/rust/workspaces.json).

Новый ZIP распаковывается в папку с пробелами и кириллицей. Проверяются точный состав, контрольные суммы и запуск обеих программ из другого рабочего каталога с пустым PATH. На синтетической записи CLI должен создать 58 кадров и звук длительностью 2,32 с. GUI открывает тестовый проект, загружает пять комплектных DLL, записывает историю в data и закрывается. Для проверки требуется интерактивный рабочий стол Windows. Эта проверка на машине сборки не заменяет тест на чистой Windows.

## Перед распространением

Архив для локальной проверки не публикуется автоматически. В манифесте финального кандидата проверьте `git.dirty=false` и соответствие commit исходникам. До публикации нужно выбрать лицензию GlitchBox, проверить условия дистрибуции моделей, DirectML и [Visual C++](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files?view=msvc-170). Для использованной статической сборки FFmpeg 8.0.1 full с GPLv3+ нужно отдельно подготовить способ предоставления соответствующих исходников и материалов сборки по [условиям FFmpeg](https://ffmpeg.org/legal.html). Эти исходники в ZIP не входят. Наличие текстов в [licenses](../licenses/Components.txt) не подтверждает выполнение всех условий.
