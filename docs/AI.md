# Подключение ИИ

Во вкладке **ИИ** выберите сервис, заполните ключ для облака и нажмите **Список моделей / проверить подключение**. Выберите текстовую модель или введите её ID вручную. Назначьте её нужным этапам в разделе «Модели по этапам».

## Ollama (локально)

ЛОКАЛЬНЫЙ ИИ. Установите Ollama, выполните ollama pull с именем модели из каталога. Запустите сервер и выберите скачанную модель. [Сервис](https://ollama.com/library)

## LM Studio (локально)

Откройте Discover, загрузите instruct-модель. В Developer включите Local Server и загрузите модель в память. [Сервис](https://lmstudio.ai/docs/developer)

## OpenAI (облако)

В проекте OpenAI настройте биллинг API и создайте project API key. Выберите текстовую модель с поддержкой Chat Completions. [Сервис](https://platform.openai.com/api-keys)

## OpenRouter (облако)

Создайте API key и добавьте кредиты в OpenRouter. Выберите ID текстовой модели в формате поставщик/модель. [Сервис](https://openrouter.ai/settings/keys)

## Claude (Anthropic)

Создайте ключ в Claude Console и настройте оплату API. Выберите модель семейства Claude, например Sonnet для сценария или Opus для аудита. Редактор сам использует Messages API. [Сервис](https://platform.claude.com/settings/keys)

## Другой OpenAI-совместимый

Введите базовый URL провайдера с поддержкой chat/completions. Вставьте его ключ и точный ID модели. Если список недоступен, ID можно ввести вручную. [Сервис](https://platform.openai.com/docs/api-reference/chat)

## DeepSeek

Откройте DeepSeek Platform, создайте API key и проверьте баланс. Вставьте ключ и выберите доступный чат-ID из списка моделей DeepSeek. [Сервис](https://platform.deepseek.com/api_keys)

## Google Gemini

Создайте Gemini API key в Google AI Studio. Вставьте ключ, выберите текстовую Gemini-модель из списка или введите ID из каталога. Используется совместимый API Google. [Сервис](https://aistudio.google.com/apikey)

## Mistral AI

Создайте ключ API в Mistral La Plateforme и активируйте доступ к моделям для рабочего пространства. Выберите доступную чат-модель Mistral. [Сервис](https://console.mistral.ai/api-keys/)

## Groq

В GroqCloud создайте API key. Вставьте ключ и выберите доступную текстовую модель Groq. При ответе 429 проверьте лимиты аккаунта. [Сервис](https://console.groq.com/keys)

## Иллюстрации и эмоции

В **Производство → Модели графики и озвучки** задайте модель Images API для фонов и портретов. По умолчанию используются GPT Image 2.6 Flare и Sunburst. Введите ключ OpenAI на вкладке производства. Для варианта эмоции включите использование эталонного портрета. При этом редактор передаёт его изображение в Images Edits API. [Документация OpenAI](https://developers.openai.com/api/docs/guides/image-generation)

## Речь и эффекты

Для Speech API укажите ID модели и имя голоса OpenAI. Для ElevenLabs введите ключ в поле ElevenLabs, ID речевой модели семейства eleven_ и voice_id из библиотеки голосов в поле голоса по умолчанию или у конкретного героя. Темп ElevenLabs задаётся ползунком. Текстовое указание по исполнению передаётся в отдельном поле поддерживаемым GPT Speech-моделям. Для ElevenLabs используются настройки голоса и темп. Ключ ElevenLabs также включает генерацию окружения. [ElevenLabs](https://elevenlabs.io/docs/overview/models) · [OpenAI Speech](https://developers.openai.com/api/docs/guides/text-to-speech)

## Проверка подключения

Нажмите **Производство → Готовность проекта и проверка подключений → Проверить доступ к моделям**. Проверка читает каталоги моделей. Доступность ID в каталоге не гарантирует достаточный баланс или поддержку всех параметров. Для пользовательского совместимого сервера с ручным ID этап проверки каталога пропускается. Реальную генерацию можно проверить на короткой сцене.
