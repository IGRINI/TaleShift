# Сайдкар инференса TaleShift

[English](README.md) | Русский

`serve.py` — это локальный процесс инференса, который использует приложение на Rust. Он может
размещать пять необязательных компонентов в одном API:

- эмбеддинги Qwen3 (`POST /v1/embeddings`);
- реранкинг Jina (`POST /rerank`);
- мультиязычное распознавание речи Whisper и faster-whisper на CPU (`POST /transcribe` с необработанным аудио WebM/WAV);
- синтез речи Qwen3 (`POST /speak`, `POST /speak_stream`);
- генерацию изображений через ComfyUI (`POST /images/generate`).

Приложение запускает этот процесс по мере необходимости и ожидает `GET /health`.
PyAV декодирует аудио из браузера с помощью библиотек, включённых в wheel-пакет, поэтому для
локального распознавания речи не требуется системный исполняемый файл ffmpeg. При включённом локальном распознавании ошибка возвращается пользователю. Только при выключенном локальном STT сервер может передать запись коннектору чата.

Сайдкар выгружает Qwen3-TTS через пять минут простоя и загружает её снова при следующем запросе к `/speak` или `/speak_stream`. В ответе `GET /health` поле `tts.up` показывает доступность сервиса, а `tts.warm` — загружена ли модель в память. Остальные компоненты продолжают работать.

## Озвучка по ролям с OmniVoice

Запустите `.\setup.cmd -OmniVoiceOnly` из корня репозитория. TaleShift встраивает `omnivoice_worker.py` в приложение и запускает его по запросу в отдельном окружении `omnivoice/.venv`. Обмен данными идёт через стандартные потоки процесса. Локальный Whisper может распознать речь в образце. Подробнее в [описании API OmniVoice](../docs/OMNIVOICE.md).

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
| `GM_STT_LANGUAGE` | Язык диктовки, например `ru`, или `auto` для автоопределения. Для faster-whisper укажите в `STT_MODEL` каталог с `model.bin`, `config.json`, `tokenizer.json` и `preprocessor_config.json`. |
| `STT_MAX_BYTES`, `STT_MAX_SECONDS` | Ограничения размера необработанного тела и длительности декодированного аудио (по умолчанию 32 МиБ / 600 с) |
| `USE_FLASH` | `auto`, `1` или `0` |
| `GMLAB_SIDECAR_PORT` | Порт API, по умолчанию `8077` |
| `GMLAB_ALLOW_RUNTIME_DOWNLOADS` | Разрешение ситуативного скачивания эмбеддера и реранкера; по умолчанию отключено. STT всегда загружается только локально |
| `IMAGE_COMFY_PORT` | Начальный порт ComfyUI (для управляемой установки по умолчанию `8188`, для внешней — `8189`) |
| `IMAGE_COMFY_URL` | Адрес существующего сервера ComfyUI |

Проверка целостности без скачивания:

```powershell
.\setup.cmd -Profile Rag -VerifyOnly
```

## Референсы

`POST /images/generate` принимает `prompt`, семейство `family` (`h3` или `qwen21`), порт `comfy_port` и опциональные имена установленных файлов `model`, `text_encoder` и `vae`. При пустом выборе используются компоненты по умолчанию для выбранной диффузионной модели. Упорядоченный массив изображений в base64 в поле `references` включает граф редактирования. Чтобы создать новую композицию с референсами в запрошенном соотношении сторон, передайте `edit_picture: false`.

| Семейство | Референсы | Параметр генерации |
| --- | --- | --- |
| MiniMax-H3-Image и P-Image-OSS | 0–8 | `megapixels` от 1 до 16, по умолчанию 16 |
| Qwen-Image 2.1, включая NoctQA | 0–6 | `steps`, по умолчанию 25 |

В `lora` можно передать имя установленной LoRA, в `lora_strength` — силу от 0 до 1, в `lora_trigger` — текст, который добавится в промпт при включённой LoRA. Ответ содержит выбранные веса, размер сохранённого изображения и количество использованных референсов в `references_used`. При `downscale_to_requested: true` после генерации большие изображения уменьшаются фильтром Lanczos. По умолчанию сохраняется исходное изображение. Маленькие изображения сохраняют свой размер.

Каталог определяет семейство по имени файла или подпапки. Переименованный файл можно положить в подпапку `MiniMax-H3-Image`, `P-Image-OSS` или `Qwen-Image-2.1` в соответствующем каталоге весов ComfyUI. Редактируемые шаблоны и их API-версии для TaleShift лежат в [workflows](workflows/).
