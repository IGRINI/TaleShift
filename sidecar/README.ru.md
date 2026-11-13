# Сайдкар инференса TaleShift

[English](README.md) | Русский

`serve.py` — это локальный процесс инференса, который использует приложение на Rust. Он может
размещать пять необязательных компонентов в одном API:

- эмбеддинги Qwen3 (`POST /v1/embeddings`);
- реранкинг Jina (`POST /rerank`);
- мультиязычное распознавание речи Whisper Small (`POST /transcribe` с необработанным аудио WebM/WAV);
- синтез речи Qwen3 (`POST /speak`, `POST /speak_stream`);
- генерацию изображений через ComfyUI (`POST /images/generate`);
- удаление фона у спрайтов персонажей (`POST /images/cutout`).

Приложение запускает этот процесс по мере необходимости и ожидает `GET /health`.
PyAV декодирует аудио из браузера с помощью библиотек, включённых в wheel-пакет, поэтому для
локального распознавания речи не требуется системный исполняемый файл ffmpeg. Когда локальное
распознавание речи недоступно или отключено, сервер на Rust продолжает использовать существующий
резервный механизм транскрибации через коннектор.

## Установка

Не собирайте окружения Python и каталоги моделей вручную. В корне репозитория
выполните:

```powershell
.\setup.cmd -Profile Rag
```

Setup использует настроенные каталоги RAG-моделей и ищет готовые снимки в локальном кэше Hugging Face. Для управляемых моделей он проверяет файлы по `models.json`.

Чтобы подключить существующий ComfyUI, передайте его адрес в `setup.cmd -ComfyUrl <URL>`. Если локальные RAG и голос не используются, setup может подготовить лёгкое окружение Python в `comfy\.venv`.

Структура по умолчанию:

```text
%LOCALAPPDATA%\gm-lab\inference\
  runtime\.venv\
  comfy\.venv\
  models\embedder\
  models\reranker\
  models\stt\
  tts\qwen17b_base\
  image\.venv\
  image\ComfyUI\
  logs\sidecar.log
```

Прежнее имя каталога `gm-lab` намеренно сохранено для совместимости
с существующими установками.

Используйте `setup.cmd -InferenceHome <path>`, чтобы разместить эту структуру в другом месте.
При повторном запуске установки скачивание моделей продолжится с места остановки. Учётные данные
Hugging Face необязательны для текущих публичных артефактов и никогда не сохраняются скриптом установки.

## Важные замечания о совместимости

- Для текстовых моделей и синтеза речи требуется NVIDIA Ampere/RTX 30 или новее с поддержкой BF16.
- Управляемый комплект FLUX.2 использует NVFP4 и требует NVIDIA Blackwell / RTX 50
  (compute capability 10 или выше).
- Flash Attention необязателен. `USE_FLASH=auto` включает его только при наличии
  импортируемого совместимого пакета.
- Jina Reranker распространяется по лицензии CC BY-NC 4.0. Метаданные лицензий энкодера изображений и VAE
  сейчас неполны. Ознакомьтесь с [`../THIRD_PARTY_NOTICES.md`](../THIRD_PARTY_NOTICES.md).

## Автономная разработка

После установки активируйте управляемое окружение или вызовите его Python напрямую:

```powershell
$root = "$env:LOCALAPPDATA\gm-lab\inference"
$env:GM_INFERENCE_HOME = $root
$env:EMBEDDER_ENABLED = "1"
$env:RERANKER_ENABLED = "1"
$env:STT_ENABLED = "1"
$env:EMBEDDER_MODEL = "$root\models\embedder"
$env:RERANKER_MODEL = "$root\models\reranker"
$env:STT_MODEL = "$root\models\stt"
$env:TTS_ENABLED = "0"
$env:IMAGE_ENABLED = "0"
& "$root\runtime\.venv\Scripts\python.exe" .\sidecar\serve.py
```

Адрес API по умолчанию — `http://127.0.0.1:8077`. Логи записываются в
`<inference-home>/logs/sidecar.log`.

Основные переменные окружения:

| Переменная | Назначение |
|---|---|
| `GM_INFERENCE_HOME` | Корень управляемой установки |
| `EMBEDDER_ENABLED`, `RERANKER_ENABLED` | Включение компонентов RAG |
| `STT_ENABLED`, `TTS_ENABLED`, `IMAGE_ENABLED` | Включение необязательных мультимедийных компонентов |
| `EMBEDDER_MODEL`, `RERANKER_MODEL`, `STT_MODEL` | Каталог предварительно установленного локального снимка |
| `EMBEDDER_QUANT`, `RERANKER_QUANT` | `bf16` или `nf4` |
| `STT_MAX_BYTES`, `STT_MAX_SECONDS` | Ограничения размера необработанного тела и длительности декодированного аудио (по умолчанию 32 МиБ / 600 с) |
| `USE_FLASH` | `auto`, `1` или `0` |
| `GMLAB_SIDECAR_PORT` | Порт API, по умолчанию `8077` |
| `GMLAB_ALLOW_RUNTIME_DOWNLOADS` | Разрешение ситуативного скачивания эмбеддера и реранкера; по умолчанию отключено. STT всегда загружается только локально |
| `IMAGE_COMFY_PORT` | Порт ComfyUI, по умолчанию `8188` |
| `IMAGE_COMFY_URL` | Адрес существующего сервера ComfyUI |
| `IMAGE_COMFY_WORKFLOW` | Совместимый Qwen-Image workflow, экспортированный в API-формате |
| `SPRITE_CUTOUT_BACKEND` | `auto` (по умолчанию), `comfy`, `onnx` или `fallback` |
| `SPRITE_CUTOUT_COMFY_MODEL` | Модель `BiRefNetRMBG`, по умолчанию `BiRefNet_toonout` |
| `SPRITE_CUTOUT_MODEL` | ONNX-модель матирования, по умолчанию `<inference-home>/models/cutout/birefnet_lite.onnx` |

## Спрайты: референсы и удаление фона

Спрайты персонажей рисуются в полный рост на простом белом фоне, фон вырезается потом.

- `POST /images/generate` принимает `references` — список картинок в base64 (не больше трёх),
  у которых модель должна сохранить персонажа; в промте они называются `<image1>`, `<image2>`.
  Workflow Qwen-Image 2.1 получает их через `TextEncodeQwenImage21` (`images.image_N`, так же,
  как режим правки по референсам в инструментах художника для ComfyUI), управляемый FLUX.2 Klein —
  через `ReferenceLatent`. Чекпоинты SDXL их игнорируют. В ответе есть `references_used`.
- `POST /images/cutout` принимает необработанные байты PNG, JPEG или WebP и сохраняет прозрачный PNG,
  обрезанный по фигуре: в последней строке стопы касаются земли. Маска берётся из первого рабочего
  источника: узла `BiRefNetRMBG` из ComfyUI-RMBG на подключённом сервере ComfyUI, ONNX-модели в
  стиле BiRefNet через onnxruntime, затем эвристики по однотонному фону. В ответе поле `method`
  называет использованный способ (`comfy`, `model` или `fallback`). Эвристика — только запасной
  вариант: белая одежда на границе с фоном страдает, поэтому поставьте один из модельных способов.

ONNX-модель должна принимать картинку `1x3xHxW` типа float (среднее и стандартное отклонение
ImageNet, переопределяются `SPRITE_CUTOUT_MEAN` и `SPRITE_CUTOUT_STD`) и возвращать маску; логиты
пропускаются через сигмоиду. `SPRITE_CUTOUT_OUTPUT_INDEX` выбирает выход у моделей с несколькими
выходами.

Проверка целостности без скачивания:

```powershell
.\setup.cmd -Profile Rag -VerifyOnly
```
