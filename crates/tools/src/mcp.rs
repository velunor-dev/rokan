//! Authenticate outside rmcp on every request, including GET, DELETE and resumption.
//! Each listener and key digest has its own rmcp session manager and cancellation
//! tree. Check session ownership even for methods and protocol versions that rmcp
//! handles without looking up the session. Register under the vault guard so a
//! concurrent revocation cannot miss a new group. Bearers live only on requests.
//! For peers without SEP-2106 support, rmcp drops non-object structuredContent.
//! Wrap those values so structuredContent and JSON text agree. A picture goes without
//! structuredContent, since some clients that find it do not look at the picture.
//! A session has one Handler and ends with it. Without sessions each request has its own,
//! so only a session that a tool call named is reported as ended.

use std::collections::HashMap;
use std::io;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::{
    Extension, Router,
    extract::{Request, State},
    http::{
        StatusCode,
        header::{AUTHORIZATION, ORIGIN},
        request::Parts,
    },
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::any,
};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, ListToolsResult, PaginatedRequestParams, ProtocolVersion,
        ServerCapabilities, ServerConfig, Tool,
    },
    service::RequestContext,
    transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager},
};
use rokan_core::access::AccessKey;
use rokan_tools_proto::{Entry, ErrorCode, ToolError, ToolName};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::service::Caller;
use crate::{MAX_REQUEST, ServerHandle, Tools, error};

type Owner = (u16, [u8; 32]);

#[derive(Default)]
pub(crate) struct Sessions(Mutex<HashMap<Owner, Arc<Group>>>);

struct Group {
    id: Uuid,
    expires_at: Option<i64>,
    manager: Arc<LocalSessionManager>,
    config: StreamableHttpServerConfig,
}

impl Sessions {
    pub(crate) fn revoked(&self, id: Uuid) {
        self.0.lock().unwrap().retain(|_, group| {
            if group.id == id {
                group.config.cancellation_token.cancel();
                return false;
            }
            true
        });
    }
}

#[derive(Clone)]
struct Http {
    tools: Arc<Tools>,
    port: u16,
    config: StreamableHttpServerConfig,
}

impl Http {
    fn group(&self, key: &AccessKey, hash: [u8; 32]) -> Result<Arc<Group>, ToolError> {
        let owner = (self.port, hash);
        let mut sessions = self.tools.sessions.0.lock().unwrap();
        if self.config.cancellation_token.is_cancelled() {
            return Err(error(ErrorCode::Unavailable));
        }
        if let Some(group) = sessions.get(&owner) {
            if group.id == key.id && group.expires_at == key.expires_at {
                return Ok(group.clone());
            }
            group.config.cancellation_token.cancel();
        }
        let config = self.config.clone().with_cancellation_token(self.config.cancellation_token.child_token());
        let group = Arc::new(Group {
            id: key.id,
            expires_at: key.expires_at,
            manager: Arc::default(),
            config,
        });
        sessions.insert(owner, group.clone());
        if let Some(at) = key.expires_at {
            let token = group.config.cancellation_token.clone();
            let tools = Arc::downgrade(&self.tools);
            tokio::spawn(async move {
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                let remaining = Duration::from_secs(at as u64).saturating_sub(now);
                tokio::select! {
                    _ = token.cancelled() => {},
                    _ = tokio::time::sleep(remaining) => {
                        if let Some(tools) = tools.upgrade() {
                            let mut sessions = tools.sessions.0.lock().unwrap();
                            if !token.is_cancelled() {
                                token.cancel();
                                sessions.remove(&owner);
                            }
                        }
                    }
                }
            });
        }
        Ok(group)
    }
}

pub async fn serve_mcp(tools: Arc<Tools>, port: u16) -> io::Result<ServerHandle> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .inspect_err(|e| log::error!(target: "tools", "mcp bind failed reason={:?}", e.kind()))?;
    let addr = listener.local_addr()?;
    let port = addr.port();
    let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    let config = StreamableHttpServerConfig::default()
        .with_allowed_origins(hosts.iter().map(|host| format!("http://{host}")))
        .enforce_origin_validation()
        .with_allowed_hosts(hosts)
        .with_max_request_body_bytes(MAX_REQUEST);
    let stop = config.cancellation_token.clone();
    let shutdown = stop.clone().cancelled_owned();
    let state = Http {
        tools: tools.clone(),
        port,
        config,
    };
    let router = Router::new()
        .route("/mcp", any(dispatch))
        .route_layer(middleware::from_fn_with_state(state, authenticate))
        .with_state(tools.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).with_graceful_shutdown(shutdown).await;
    });
    log::info!(target: "tools", "mcp started port={port}");
    Ok(ServerHandle {
        path: None,
        addr: Some(addr),
        shutdown: Mutex::new(Some(Box::new(move || {
            log::info!(target: "tools", "mcp stopping");
            stop.cancel();
            tools
                .sessions
                .0
                .lock()
                .unwrap()
                .retain(|_, group| !group.config.cancellation_token.is_cancelled());
        }))),
    })
}

async fn authenticate(State(state): State<Http>, mut req: Request, next: Next) -> Result<Response, StatusCode> {
    let headers = req.headers();
    if headers.get_all(ORIGIN).iter().count() > 1
        || headers
            .get(ORIGIN)
            .is_some_and(|o| !state.config.allowed_origins.iter().any(|allowed| o == allowed))
    {
        return Err(StatusCode::FORBIDDEN);
    }
    if headers.get_all(AUTHORIZATION).iter().count() != 1 {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let (scheme, key) = headers[AUTHORIZATION]
        .to_str()
        .ok()
        .and_then(|value| value.split_once(' '))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !scheme.eq_ignore_ascii_case("Bearer") || key.is_empty() {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let hash = Sha256::digest(key.as_bytes()).into();
    let tools = state.tools.clone();
    let group = match tools.with_key(key, move |verified, _| state.group(verified, hash)).await {
        Ok(group) => group,
        Err(err) => {
            return match err.code {
                ErrorCode::Denied => Ok((StatusCode::FORBIDDEN, err.message).into_response()),
                ErrorCode::InvalidKey => Err(StatusCode::UNAUTHORIZED),
                _ => Err(StatusCode::SERVICE_UNAVAILABLE),
            };
        }
    };
    if headers.get_all("mcp-session-id").iter().count() > 1 {
        return Err(StatusCode::NOT_FOUND);
    }
    if let Some(id) = headers.get("mcp-session-id") {
        let id = id.to_str().map_err(|_| StatusCode::NOT_FOUND)?;
        if !group.manager.sessions.read().await.contains_key(id) {
            return Err(StatusCode::NOT_FOUND);
        }
    }
    let secret = Zeroizing::new(key.to_owned());
    req.headers_mut().remove(AUTHORIZATION);
    req.extensions_mut().insert(secret);
    req.extensions_mut().insert(group);
    Ok(next.run(req).await)
}

async fn dispatch(State(tools): State<Arc<Tools>>, Extension(group): Extension<Arc<Group>>, mut req: Request) -> Response {
    req.extensions_mut().remove::<Arc<Group>>();
    let service = StreamableHttpService::new(move || Ok(Handler(tools.clone(), OnceLock::new())), group.manager.clone(), group.config.clone());
    tokio::select! {
        biased;
        _ = group.config.cancellation_token.cancelled() => StatusCode::UNAUTHORIZED.into_response(),
        response = service.handle(req) => response.into_response(),
    }
}

struct Handler(Arc<Tools>, OnceLock<String>);

impl Drop for Handler {
    fn drop(&mut self) {
        if let Some(session) = self.1.get() {
            self.0.left(session);
        }
    }
}

impl Handler {
    fn session(&self, ctx: &RequestContext<RoleServer>) -> Option<String> {
        if !has_sessions(ctx) {
            return None;
        }
        let id = ctx.extensions.get::<Parts>()?.headers.get("mcp-session-id")?.to_str().ok()?;
        Some(self.1.get_or_init(|| id.to_owned()).clone())
    }
}

fn has_sessions(ctx: &RequestContext<RoleServer>) -> bool {
    ctx.protocol_version().is_none_or(|v| v.as_str() < ProtocolVersion::V_2026_07_28.as_str())
}

fn pictured(mut value: Value) -> CallToolResult {
    let image = value["image"].take();
    if let Some(rest) = value.as_object_mut() {
        rest.remove("image");
    }
    let part = |name: &str| image[name].as_str().unwrap_or_default();
    CallToolResult::success(vec![ContentBlock::image(part("data"), part("mime")), ContentBlock::text(value.to_string())])
}

fn bearer(ctx: &RequestContext<RoleServer>) -> Result<&str, ErrorData> {
    ctx.extensions
        .get::<Parts>()
        .and_then(|p| p.extensions.get::<Zeroizing<String>>())
        .map(|s| s.as_str())
        .ok_or_else(|| ErrorData::internal_error("Missing request identity", None))
}

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(Implementation::new("Rokan", env!("CARGO_PKG_VERSION")))
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, ctx: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        let list = self
            .0
            .list(bearer(&ctx)?)
            .await
            .map_err(|e| ErrorData::internal_error(e.message.clone(), Some(json!(e))))?;
        let tools = list
            .into_iter()
            .filter(|info| info.entry != Entry::SocketOnly)
            .map(|info| {
                let Value::String(name) = json!(info.name) else {
                    return Err(ErrorData::internal_error("Invalid tool name", None));
                };
                let schema = info
                    .params_schema
                    .as_object()
                    .ok_or_else(|| ErrorData::internal_error("Invalid tool schema", None))?;
                Ok(Tool::new(name, info.summary_en, schema.clone()))
            })
            .collect::<Result<Vec<_>, ErrorData>>()?;
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(&self, request: CallToolRequestParams, ctx: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        let name = serde_json::from_value::<ToolName>(Value::String(request.name.into_owned())).map_err(|_| ErrorData::invalid_params("Unknown tool", None))?;
        let args = Value::Object(request.arguments.unwrap_or_default());
        let result = tokio::select! {
            _ = ctx.ct.cancelled() => Err(error(ErrorCode::Cancelled)),
            result = self.0.call_from(bearer(&ctx)?, name, args, Caller::Mcp(self.session(&ctx))) => result,
        };
        Ok(match result {
            Ok(value) if matches!(name, ToolName::Screenshot | ToolName::Clipboard) && value["image"].is_object() => pictured(value),
            Ok(value) if !value.is_object() && has_sessions(&ctx) => CallToolResult::structured(json!({"result":value})),
            Ok(value) => CallToolResult::structured(value),
            Err(err) => CallToolResult::structured_error(json!(err)),
        }
        .into())
    }
}
