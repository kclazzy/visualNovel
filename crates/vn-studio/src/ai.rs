//! Подключение ИИ: облачного (OpenAI-совместимые сервисы, Anthropic) и локального (Ollama, LM Studio).
//! Построение запроса и разбор ответа — чистые функции; сеть только в `send`.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Protocol {
    /// `POST {адрес}/chat/completions` — OpenAI, OpenRouter, Ollama, LM Studio, llama.cpp и другие.
    #[default]
    OpenAi,
    /// `POST {адрес}/messages` — Anthropic.
    Anthropic,
}

pub struct Preset {
    pub setup: [&'static str; 2],
    pub docs: &'static str,
    pub name: &'static str,
    pub protocol: Protocol,
    pub base_url: &'static str,
    pub local: bool,
}

pub const PRESETS: [Preset; 14] = [
    Preset { setup: ["Установите Ollama по ссылке ниже и запустите службу.", "Выберите модель в библиотеке. В терминале выполните ollama pull ИМЯ_МОДЕЛИ и дождитесь загрузки."], docs: "https://ollama.com/library", name: "Ollama (локально)", protocol: Protocol::OpenAi, base_url: "http://localhost:11434/v1", local: true },
    Preset { setup: ["Установите LM Studio. В Discover загрузите модель для чата с пометкой Instruct.", "В Developer загрузите модель в память и включите Local Server. Сверьте адрес сервера с полем редактора."], docs: "https://lmstudio.ai/docs/developer", name: "LM Studio (локально)", protocol: Protocol::OpenAi, base_url: "http://localhost:1234/v1", local: true },
    Preset { setup: ["Откройте проект в OpenAI Platform и настройте оплату API.", "В API keys создайте ключ проекта с доступом к выбранной модели и скопируйте его."], docs: "https://platform.openai.com/api-keys", name: "OpenAI (облако)", protocol: Protocol::OpenAi, base_url: "https://api.openai.com/v1", local: false },
    Preset { setup: ["Откройте OpenRouter, войдите в аккаунт и проверьте кредиты.", "В Settings → Keys создайте ключ. Для модели используйте полный ID вида организация/модель."], docs: "https://openrouter.ai/settings/keys", name: "OpenRouter (облако)", protocol: Protocol::OpenAi, base_url: "https://openrouter.ai/api/v1", local: false },
    Preset { setup: ["Войдите в Claude Console, выберите рабочее пространство и настройте оплату API.", "В API keys создайте и скопируйте ключ рабочего пространства. Редактор использует Anthropic Messages API."], docs: "https://platform.claude.com/settings/keys", name: "Claude (Anthropic)", protocol: Protocol::Anthropic, base_url: "https://api.anthropic.com/v1", local: false },
    Preset { setup: ["В документации своего сервиса найдите базовый URL для Chat Completions и получите ключ API.", "Введите базовый URL в поле адреса. Укажите часть адреса до /chat/completions."], docs: "https://platform.openai.com/docs/api-reference/chat", name: "Другой OpenAI-совместимый", protocol: Protocol::OpenAi, base_url: "", local: false },
    Preset { setup: ["Войдите в DeepSeek Platform и проверьте баланс API.", "В API keys нажмите Create new API key и скопируйте ключ. Используйте ID чат-модели из каталога DeepSeek."], docs: "https://platform.deepseek.com/api_keys", name: "DeepSeek", protocol: Protocol::OpenAi, base_url: "https://api.deepseek.com/v1", local: false },
    Preset { setup: ["Откройте Google AI Studio и выберите проект с доступом к Gemini API.", "Создайте API key в этом проекте. Для текстовой модели используется OpenAI-совместимый адрес Gemini."], docs: "https://aistudio.google.com/apikey", name: "Google Gemini", protocol: Protocol::OpenAi, base_url: "https://generativelanguage.googleapis.com/v1beta/openai", local: false },
    Preset { setup: ["Войдите в Mistral La Plateforme и активируйте доступ к API в рабочем пространстве.", "В разделе API keys создайте ключ этого пространства и скопируйте его."], docs: "https://console.mistral.ai/api-keys/", name: "Mistral AI", protocol: Protocol::OpenAi, base_url: "https://api.mistral.ai/v1", local: false },
    Preset { setup: ["Откройте GroqCloud Console и выберите нужную организацию.", "Создайте ключ в API Keys. Проверьте лимиты запросов выбранной модели в кабинете."], docs: "https://console.groq.com/keys", name: "Groq", protocol: Protocol::OpenAi, base_url: "https://api.groq.com/openai/v1", local: false },
    Preset { setup: ["Откройте xAI Console, выберите команду и проверьте её баланс.", "Создайте API key с доступом к чат-модели Grok и скопируйте ключ."], docs: "https://docs.x.ai", name: "xAI (Grok)", protocol: Protocol::OpenAi, base_url: "https://api.x.ai/v1", local: false },
    Preset { setup: ["Создайте аккаунт Together AI и проверьте баланс.", "В Settings → API Keys создайте ключ. В каталоге выберите чат-модель с Serverless-доступом и скопируйте полный ID."], docs: "https://docs.together.ai/docs/openai-api-compatibility", name: "Together AI", protocol: Protocol::OpenAi, base_url: "https://api.together.xyz/v1", local: false },
    Preset { setup: ["Войдите в Fireworks AI и откройте раздел API Keys.", "Создайте ключ. Скопируйте ID доступной модели вида accounts/fireworks/models/… или ID собственного развёртывания."], docs: "https://docs.fireworks.ai/tools-sdks/openai-compatibility", name: "Fireworks AI", protocol: Protocol::OpenAi, base_url: "https://api.fireworks.ai/inference/v1", local: false },
    Preset { setup: ["Активируйте Alibaba Cloud Model Studio и выберите регион рабочего пространства.", "Создайте DashScope API key в этом регионе. Адрес по умолчанию относится к Singapore. Для другого региона введите его совместимый адрес."], docs: "https://www.alibabacloud.com/help/en/model-studio/compatibility-of-openai-with-dashscope", name: "Qwen (Model Studio)", protocol: Protocol::OpenAi, base_url: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", local: false },
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AiSettings {
    #[serde(default)]
    pub single_model: Option<bool>,
    #[serde(default)]
    connections: std::collections::BTreeMap<usize,(String,String,String)>,
    #[serde(default)]
    roles: std::collections::BTreeMap<String,(usize,String)>,
    pub preset: usize,
    pub protocol: Protocol,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self { single_model: None, connections: Default::default(), roles: Default::default(), preset: 0, protocol: PRESETS[0].protocol, base_url: PRESETS[0].base_url.into(), api_key: String::new(), model: String::new() }
    }
}

impl AiSettings {
    pub fn for_production(&self, media_key: &str, ambience_key: &str) -> Self {
        let mut settings = self.clone();
        let single = self.single_model.unwrap_or_else(|| !self.roles.contains_key("image") && media_key.trim().is_empty() && ambience_key.trim().is_empty());
        if single { settings.roles.clear(); }
        settings.single_model = Some(single);
        settings
    }
    pub fn use_preset(&mut self, index: usize) {
        self.connections.insert(self.preset,(self.base_url.clone(),self.api_key.clone(),self.model.clone()));
        let p = &PRESETS[index];
        self.preset=index;
        self.protocol=p.protocol;
        (self.base_url,self.api_key,self.model)=self.connections.get(&index).cloned().unwrap_or_else(||(p.base_url.into(),String::new(),String::new()));
    }
    pub fn assign_role(&mut self,role:&str){self.roles.insert(role.into(),(self.preset,self.model.clone()));}
    pub fn assigned(&self, role: &str) -> Option<Self> { self.roles.get(role).map(|_| self.for_role(role)) }
    pub fn clear_role(&mut self,role:&str){self.roles.remove(role);}
    pub fn for_role(&self,role:&str)->Self{
        let mut settings=self.clone();
        if let Some((preset,model))=self.roles.get(role).filter(|(p,_)|*p<PRESETS.len()){
            settings.use_preset(*preset);
            settings.model=model.clone();
        }
        settings
    }
    pub fn is_local(&self) -> bool {
        PRESETS.get(self.preset).is_some_and(|p| p.local)
    }
    /// Чего не хватает, чтобы отправить запрос.
    pub fn missing(&self) -> Option<&'static str> {
        if self.base_url.trim().is_empty() {
            Some("Укажите адрес сервера ИИ.")
        } else if self.model.trim().is_empty() {
            Some("Укажите модель (кнопка «Список моделей» покажет доступные).")
        } else if !self.is_local() && self.api_key.trim().is_empty() {
            Some("Для облачного ИИ нужен ключ API.")
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HttpRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// `None` — запрос GET.
    pub body: Option<Value>,
}

pub(crate) fn bearer_header(value: &str) -> String {
    let value = value.trim();
    let token = value.split_once(char::is_whitespace)
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map_or(value, |(_, token)| token.trim_start());
    format!("Bearer {token}")
}

fn credential_error(s: &AiSettings, task: &str) -> String {
    let provider = PRESETS.get(s.preset).map_or("Пользовательский сервис", |p| p.name);
    format!("{task} · {provider} / {}: HTTP 401. Сервис отклонил ключ API. Выберите этого провайдера в «Производстве», обновите ключ и проверьте подключение.", s.model)
}

fn headers(s: &AiSettings) -> Vec<(String, String)> {
    let key = s.api_key.trim();
    match s.protocol {
        Protocol::Anthropic => vec![("x-api-key".into(), key.into()), ("anthropic-version".into(), "2023-06-01".into())],
        Protocol::OpenAi if key.is_empty() => vec![],
        Protocol::OpenAi => vec![("Authorization".into(), bearer_header(key))],
    }
}

fn endpoint(s: &AiSettings, path: &str) -> String {
    format!("{}/{path}", s.base_url.trim().trim_end_matches('/'))
}

pub fn chat_request(s: &AiSettings, system: &str, user: &str) -> HttpRequest {
    let model = s.model.trim();
    let (path, body) = match s.protocol {
        Protocol::OpenAi => ("chat/completions", json!({ "model": model, "stream": false, "messages": [{ "role": "system", "content": system }, { "role": "user", "content": user }] })),
        Protocol::Anthropic => ("messages", json!({ "model": model, "max_tokens": 8000, "system": system, "messages": [{ "role": "user", "content": user }] })),
    };
    HttpRequest { url: endpoint(s, path), headers: headers(s), body: Some(body) }
}

pub fn models_request(s: &AiSettings) -> HttpRequest {
    HttpRequest { url: endpoint(s, "models"), headers: headers(s), body: None }
}

fn api_error(status: u16, reply: &Value) -> String {
    let detail = reply["error"]["message"].as_str().or(reply["error"].as_str()).or(reply["message"].as_str()).unwrap_or("подробностей нет");
    let hint = match status {
        401 | 403 => " Проверьте ключ API.",
        404 => " Проверьте адрес сервера и название модели.",
        429 => " Превышен лимит запросов или закончился баланс.",
        _ => "",
    };
    format!("Сервер ИИ ответил ошибкой {status}: {detail}.{hint}")
}

/// Текст ответа модели.
pub fn chat_reply(protocol: Protocol, status: u16, reply: &Value) -> Result<String, String> {
    if !(200..300).contains(&status) {
        return Err(api_error(status, reply));
    }
    let text = match protocol {
        Protocol::OpenAi => reply["choices"][0]["message"]["content"].as_str().map(str::to_string),
        Protocol::Anthropic => reply["content"].as_array().map(|parts| parts.iter().filter_map(|p| p["text"].as_str()).collect::<String>()),
    };
    text.filter(|t| !t.trim().is_empty()).ok_or_else(|| "ИИ вернул пустой ответ. Попробуйте другую модель.".to_string())
}

pub fn models_reply(status: u16, reply: &Value) -> Result<Vec<String>, String> {
    if !(200..300).contains(&status) {
        return Err(api_error(status, reply));
    }
    let mut names: Vec<String> = reply["data"].as_array().map(|a| a.iter().filter_map(|m| m["id"].as_str().map(str::to_string)).collect()).unwrap_or_default();
    names.sort();
    Ok(names)
}

/// Отправить запрос. Возвращает код ответа и тело.
pub fn send(req: &HttpRequest) -> Result<(u16, Value), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(std::time::Duration::from_secs(600))).build().into();
    let connect = |e: ureq::Error| format!("Не удалось связаться с {}: {e}. Для локального ИИ проверьте, что программа запущена; для облачного — интернет.", req.url);
    let mut resp = match &req.body {
        Some(body) => {
            let mut r = agent.post(&req.url);
            for (k, v) in &req.headers {
                r = r.header(k, v);
            }
            r.send_json(body).map_err(connect)?
        }
        None => {
            let mut r = agent.get(&req.url);
            for (k, v) in &req.headers {
                r = r.header(k, v);
            }
            r.call().map_err(connect)?
        }
    };
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().map_err(|e| format!("Ответ сервера ИИ не прочитан: {e}"))?;
    Ok((status, serde_json::from_str(&text).unwrap_or_else(|_| json!({ "message": text.chars().take(300).collect::<String>() }))))
}

pub(crate) fn send_for(s: &AiSettings, task: &str, req: &HttpRequest) -> Result<(u16, Value), String> {
    match send(req)? {
        (401, _) => Err(credential_error(s, task)),
        response => Ok(response),
    }
}

pub fn ask(s: &AiSettings, system: &str, user: &str) -> Result<String, String> {
    let (status, reply) = send_for(s, "Запрос к модели", &chat_request(s, system, user))?;
    chat_reply(s.protocol, status, &reply)
}

pub fn list_models(s: &AiSettings) -> Result<Vec<String>, String> {
    let (status, reply) = send_for(s, "Каталог моделей", &models_request(s))?;
    models_reply(status, &reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(preset: usize, key: &str, model: &str) -> AiSettings {
        let mut s = AiSettings::default();
        s.use_preset(preset);
        s.api_key = key.into();
        s.model = model.into();
        s
    }

    #[test]
    fn local_request_has_no_key_and_uses_chat_completions() {
        let r = chat_request(&settings(0, "", "m1"), "sys", "idea");
        assert_eq!(r.url, "http://localhost:11434/v1/chat/completions");
        assert!(r.headers.is_empty());
        let body = r.body.unwrap();
        assert_eq!(body["model"], "m1");
        assert_eq!(body["messages"][0], json!({"role": "system", "content": "sys"}));
        assert_eq!(body["messages"][1]["content"], "idea");
    }

    #[test]
    fn cloud_requests_carry_the_key_in_the_right_header() {
        let r = chat_request(&settings(2, " sk-1 ", "m"), "s", "u");
        assert_eq!(r.headers, vec![("Authorization".to_string(), "Bearer sk-1".to_string())]);
        let mut a = settings(4, "key", "m");
        a.base_url.push('/');
        let r = chat_request(&a, "s", "u");
        assert_eq!(r.url, "https://api.anthropic.com/v1/messages");
        assert!(r.headers.contains(&("x-api-key".to_string(), "key".to_string())));
        let body = r.body.unwrap();
        assert_eq!(body["system"], "s");
        assert!(body["max_tokens"].as_u64().unwrap() > 0);
    }

    #[test]
    fn replies_of_both_protocols_are_read() {
        let openai = json!({"choices": [{"message": {"content": "{\"scenes\":[]}"}}]});
        assert_eq!(chat_reply(Protocol::OpenAi, 200, &openai).unwrap(), "{\"scenes\":[]}");
        let anthropic = json!({"content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]});
        assert_eq!(chat_reply(Protocol::Anthropic, 200, &anthropic).unwrap(), "ab");
        assert!(chat_reply(Protocol::OpenAi, 200, &json!({"choices": []})).is_err());
    }

    #[test]
    fn pasted_bearer_credentials_are_sent_once() {
        let s = AiSettings { api_key: " bearer abc ".into(), ..Default::default() };
        assert_eq!(models_request(&s).headers[0].1, "Bearer abc");
    }

    #[test]
    fn errors_explain_what_to_check() {
        let e = chat_reply(Protocol::OpenAi, 401, &json!({"error": {"message": "bad key"}})).unwrap_err();
        assert!(e.contains("bad key") && e.contains("ключ"), "{e}");
        let e = models_reply(404, &json!({"error": "model not found"})).unwrap_err();
        assert!(e.contains("model not found") && e.contains("адрес"), "{e}");
    }

    #[test]
    fn models_are_listed_sorted() {
        assert_eq!(models_reply(200, &json!({"data": [{"id": "b"}, {"id": "a"}]})).unwrap(), vec!["a", "b"]);
    }

    #[test]
    fn missing_settings_are_named() {
        assert!(settings(0, "", "").missing().unwrap().contains("модель"));
        assert!(settings(0, "", "m").missing().is_none(), "локальному ИИ ключ не нужен");
        assert!(settings(2, "", "m").missing().unwrap().contains("ключ"));
        assert!(settings(5, "k", "m").missing().unwrap().contains("адрес"));
    }
}
