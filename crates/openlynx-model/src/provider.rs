//! Provider-owned URLs and credentials; caller headers never cross this boundary.
use crate::{
    CodecError, Request,
    config::{Api, EndpointPath, Provider, UpstreamAuth},
    runtime::BuildError,
};
use reqwest::{
    Client, Url,
    header::{HeaderName, HeaderValue},
};
use serde_json::Value;

pub(crate) struct Driver {
    client: Client,
    base: Url,
    endpoint: Option<EndpointPath>,
    pub(crate) api: Api,
    pub(crate) native_chat: bool,
    credential: Option<(HeaderName, HeaderValue)>,
}

/// Several wire APIs on one upstream target share a connection pool and credentials.
pub(crate) struct Drivers {
    primary: Driver,
    alternatives: Vec<Driver>,
}

impl Drivers {
    pub(crate) fn new(config: &Provider) -> Result<Self, BuildError> {
        let mut base = Url::parse(&config.base_url).map_err(|_| BuildError)?;
        base.set_path(&format!("{}/", base.path().trim_end_matches('/')));
        let mut client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never());
        if let Some(url) = config.transport.proxy().map_err(|_| BuildError)? {
            client = client.proxy(reqwest::Proxy::all(url).map_err(|_| BuildError)?);
        }
        if config.transport.http1_only {
            client = client.http1_only();
        }
        let client = client.build().map_err(|_| BuildError)?;
        let mut endpoints = config.endpoints.iter();
        let build = |endpoint| Driver::new(config, client.clone(), base.clone(), endpoint);
        Ok(Self {
            primary: build(endpoints.next())?,
            alternatives: endpoints
                .map(|path| build(Some(path)))
                .collect::<Result<_, _>>()?,
        })
    }

    pub(crate) fn select(&self, target: Api, allowed: &[Api]) -> Option<&Driver> {
        let workload = target.workload();
        let mut matching = std::iter::once(&self.primary)
            .chain(&self.alternatives)
            .filter(|d| {
                d.api.workload() == workload && (allowed.is_empty() || allowed.contains(&d.api))
            });
        let first = matching.next()?;
        if first.api == target {
            Some(first)
        } else {
            Some(matching.find(|d| d.api == target).unwrap_or(first))
        }
    }
}

impl Driver {
    fn new(
        config: &Provider,
        client: Client,
        base: Url,
        endpoint: Option<&EndpointPath>,
    ) -> Result<Self, BuildError> {
        let api = endpoint.map_or_else(|| config.api.ok_or(BuildError), |path| Ok(path.api()))?;
        let credential = config
            .api_key
            .as_ref()
            .map(|secret| {
                let (name, value) = match (config.auth, api) {
                    (
                        UpstreamAuth::AzureApiKey,
                        Api::ChatCompletions
                        | Api::Responses
                        | Api::Embeddings
                        | Api::SystemOne
                        | Api::Decisions,
                    ) => ("api-key", secret.clone()),
                    (
                        _,
                        Api::ChatCompletions
                        | Api::Responses
                        | Api::Embeddings
                        | Api::SystemOne
                        | Api::Decisions,
                    ) => ("authorization", format!("Bearer {secret}")),
                    (_, Api::Messages) => ("x-api-key", secret.clone()),
                    (
                        _,
                        Api::GenerateContent
                        | Api::EmbedContent
                        | Api::Interactions
                        | Api::GeminiDecisions,
                    ) => ("x-goog-api-key", secret.clone()),
                };
                let mut value = HeaderValue::from_str(&value).map_err(|_| BuildError)?;
                value.set_sensitive(true);
                Ok::<_, BuildError>((HeaderName::from_static(name), value))
            })
            .transpose()?;
        Ok(Self {
            client,
            base,
            endpoint: endpoint.cloned(),
            api,
            native_chat: config.native_chat,
            credential,
        })
    }

    pub(crate) fn encode(&self, request: &Request) -> Result<Value, CodecError> {
        match request {
            Request::Chat(request) => self
                .api
                .chat_format()
                .ok_or_else(|| CodecError("provider does not support this workload".into()))?
                .codec()
                .request_from_ir(request),
            Request::Embedding(request) => self
                .api
                .embedding_format()
                .ok_or_else(|| CodecError("provider does not support this workload".into()))?
                .codec()
                .request_from_ir(request),
            Request::Decision(request) => self
                .api
                .decision_format()
                .ok_or_else(|| CodecError("provider does not support this workload".into()))?
                .codec()
                .request_from_ir(request),
        }
    }

    pub(crate) async fn send(
        &self,
        model: &str,
        streaming: bool,
        body: &Value,
    ) -> Result<reqwest::Response, reqwest::Error> {
        let variant = if self.api == Api::EmbedContent {
            body.get("requests").is_some()
        } else {
            streaming
        };
        let url = self.request_url(model, variant);
        let mut builder = self.client.post(url).json(body);
        if let Some((name, value)) = &self.credential {
            builder = builder.header(name, value);
        }
        if self.api == Api::Messages {
            builder = builder.header("anthropic-version", "2023-06-01");
        }
        if self.api == Api::Interactions && streaming {
            builder = builder.header("accept", "text/event-stream");
        }
        builder.send().await
    }

    fn request_url(&self, model: &str, variant: bool) -> Url {
        let mut url = self.base.clone();
        if let Some(endpoint) = &self.endpoint {
            return endpoint.resolve(url, model, variant);
        }
        // Model names are validated as a single safe segment during candidate construction.
        let endpoint = match self.api {
            Api::Embeddings => "embeddings".to_owned(),
            Api::ChatCompletions => "chat/completions".to_owned(),
            Api::Responses => "responses".to_owned(),
            Api::Messages => "messages".to_owned(),
            Api::Interactions => "interactions".to_owned(),
            Api::SystemOne => "systemone".to_owned(),
            Api::Decisions | Api::GeminiDecisions => "decisions".to_owned(),
            Api::GenerateContent => format!(
                "models/{}:{}",
                model.strip_prefix("models/").unwrap_or(model),
                if variant {
                    "streamGenerateContent"
                } else {
                    "generateContent"
                }
            ),
            Api::EmbedContent => format!(
                "models/{}:{}",
                model.strip_prefix("models/").unwrap_or(model),
                if variant {
                    "batchEmbedContents"
                } else {
                    "embedContent"
                }
            ),
        };
        url.set_path(&format!("{}{endpoint}", self.base.path()));
        if self.api == Api::GenerateContent && variant {
            url.query_pairs_mut().append_pair("alt", "sse");
        }
        url
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    async fn capture_request(driver: &Driver, model: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            let raw = String::from_utf8_lossy(&buf[..n]).to_string();
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .await;
            raw
        });

        let mut base = Url::parse(&format!("http://{addr}")).unwrap();
        base.set_path("/");
        let local_driver = Driver {
            client: driver.client.clone(),
            base,
            endpoint: driver.endpoint.clone(),
            api: driver.api,
            native_chat: driver.native_chat,
            credential: driver.credential.clone(),
        };
        let resp = local_driver
            .send(model, false, &serde_json::json!({ "model": model }))
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        server.await.unwrap()
    }

    #[tokio::test]
    async fn azure_auth_uses_api_key_for_openai_and_x_api_key_for_messages() {
        let provider = Provider {
            native_chat: true,
            api: None,
            base_url: "http://127.0.0.1".into(),
            endpoints: vec![
                "/openai/v1/chat/completions".to_owned().try_into().unwrap(),
                "/openai/v1/responses".to_owned().try_into().unwrap(),
                "/openai/v1/embeddings".to_owned().try_into().unwrap(),
                "/anthropic/v1/messages".to_owned().try_into().unwrap(),
            ],
            api_key: Some("azure-secret".into()),
            auth: UpstreamAuth::AzureApiKey,
            transport: Default::default(),
        };
        let drivers = Drivers::new(&provider).unwrap();

        for (api, expected_path) in [
            (Api::ChatCompletions, "/openai/v1/chat/completions"),
            (Api::Responses, "/openai/v1/responses"),
            (Api::Embeddings, "/openai/v1/embeddings"),
        ] {
            let driver = drivers.select(api, &[]).unwrap();
            let raw = capture_request(driver, "gpt-4o").await;
            let lower = raw.to_ascii_lowercase();
            assert!(raw.starts_with(&format!("POST {expected_path} ")), "{raw}");
            assert!(lower.contains("api-key: azure-secret\r\n"), "{raw}");
            assert!(!lower.contains("authorization:"), "{raw}");
        }

        let messages = drivers.select(Api::Messages, &[]).unwrap();
        let raw = capture_request(messages, "claude-sonnet-4-5").await;
        let lower = raw.to_ascii_lowercase();
        assert!(raw.starts_with("POST /anthropic/v1/messages "), "{raw}");
        assert!(lower.contains("x-api-key: azure-secret\r\n"), "{raw}");
        assert!(lower.contains("anthropic-version: 2023-06-01\r\n"), "{raw}");
        assert!(!lower.contains("\napi-key:"), "{raw}");
    }
}
