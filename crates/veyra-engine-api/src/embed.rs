//! M274 embed facade tier 1: the clean door for embedders.
//! Opaque handles, sync, thread-affine (!Send/!Sync via
//! PhantomData<*mut ()>), primitive/String/Vec types only —
//! no internal engine types in signatures. The wide legacy
//! surface stays for DevTools/BiDi/CLI; new embedders use this.
use crate::{Config, CookieInput, Engine, JsValue, RenderingMode};
use std::collections::HashMap;
use std::marker::PhantomData;

pub const EMBED_METHODS: &[&str] = &[
    "new","with_options","version","methods","default_context",
    "create_context","dispose_context","list_contexts","context_count",
    "set_rendering_mode","rendering_mode","create_page","close_page",
    "list_pages","activate_page","page_context","navigate","load_html",
    "reload","title","url","text","html","evaluate","query_text",
    "click","set_viewport","viewport","screenshot_png","print_pdf",
    "cookies","set_cookie","clear_cookies","console_messages",
    "script_errors","tick","set_scripts_enabled","scripts_enabled",
    "last_status",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbedError(pub String);
impl std::fmt::Display for EmbedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}", self.0) }
}
impl std::error::Error for EmbedError {}
fn err<T>(m: impl Into<String>) -> Result<T, EmbedError> { Err(EmbedError(m.into())) }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContextHandle(u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageHandle(u64);

#[derive(Debug, Clone, PartialEq)]
pub enum EmbedValue { Null, Bool(bool), Number(f64), String(String) }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbedCookie { pub name: String, pub value: String, pub domain: String }

#[derive(Debug, Clone, Default)]
pub struct EmbedOptions {
    pub user_agent: Option<String>,
    pub private_mode: bool,
    pub viewport: Option<(f32, f32)>,
}

pub struct Embed {
    engine: Engine,
    contexts: HashMap<u64, String>,
    pages: HashMap<u64, (u64, u64)>, // page -> (tab, context)
    next: u64,
    _thread: PhantomData<*mut ()>,
}

impl Embed {
    pub fn new() -> Self { Self::with_options(EmbedOptions::default()) }
    pub fn with_options(opts: EmbedOptions) -> Self {
        let mut config = Config::default();
        if let Some(ua) = opts.user_agent { config.user_agent = ua; }
        config.private_mode = opts.private_mode;
        let mut engine = Engine::new(config);
        if let Some((w, h)) = opts.viewport { engine.resize(w, h); }
        let mut contexts = HashMap::new();
        contexts.insert(0, "default".to_string());
        Self { engine, contexts, pages: HashMap::new(), next: 1, _thread: PhantomData }
    }
    pub fn version() -> &'static str { Engine::version() }
    pub fn methods() -> &'static [&'static str] { EMBED_METHODS }
    pub fn default_context(&self) -> ContextHandle { ContextHandle(0) }

    fn ctx_id(&self, c: ContextHandle) -> Result<String, EmbedError> {
        self.contexts.get(&c.0).cloned().ok_or_else(|| EmbedError("unknown context handle".into()))
    }
    fn tab_id(&self, p: PageHandle) -> Result<u64, EmbedError> {
        self.pages.get(&p.0).map(|v| v.0).ok_or_else(|| EmbedError("unknown page handle".into()))
    }
    fn activate(&mut self, p: PageHandle) -> Result<(), EmbedError> {
        let tab = self.tab_id(p)?;
        if self.engine.browser_mut().switch_to_tab(tab) { Ok(()) } else { err("page tab gone") }
    }

    pub fn create_context(&mut self, rendering_mode: &str) -> Result<ContextHandle, EmbedError> {
        let mode = RenderingMode::parse(rendering_mode).map_err(EmbedError)?;
        let id = self.engine.create_browser_context_with_mode(mode);
        let h = self.next; self.next += 1;
        self.contexts.insert(h, id);
        Ok(ContextHandle(h))
    }
    pub fn dispose_context(&mut self, c: ContextHandle) -> Result<(), EmbedError> {
        let id = self.ctx_id(c)?;
        self.engine.dispose_browser_context(&id).map_err(EmbedError)?;
        self.contexts.remove(&c.0);
        self.pages.retain(|_, v| v.1 != c.0);
        Ok(())
    }
    pub fn list_contexts(&self) -> Vec<ContextHandle> {
        let mut v: Vec<_> = self.contexts.keys().map(|k| ContextHandle(*k)).collect();
        v.sort_by_key(|h| h.0); v
    }
    pub fn context_count(&self) -> usize { self.contexts.len() }
    pub fn set_rendering_mode(&mut self, c: ContextHandle, mode: &str) -> Result<(), EmbedError> {
        let id = self.ctx_id(c)?;
        let m = RenderingMode::parse(mode).map_err(EmbedError)?;
        self.engine.set_rendering_mode(&id, m).map_err(EmbedError)
    }
    pub fn rendering_mode(&self, c: ContextHandle) -> Result<String, EmbedError> {
        Ok(self.engine.rendering_mode(&self.ctx_id(c)?).as_str().to_string())
    }

    pub fn create_page(&mut self, c: ContextHandle) -> Result<PageHandle, EmbedError> {
        let id = self.ctx_id(c)?;
        let tab = self.engine.browser_mut().new_tab_in_context(&id);
        let h = self.next; self.next += 1;
        self.pages.insert(h, (tab, c.0));
        Ok(PageHandle(h))
    }
    pub fn close_page(&mut self, p: PageHandle) -> Result<bool, EmbedError> {
        let tab = self.tab_id(p)?;
        let ok = self.engine.close_tab(tab);
        if ok { self.pages.remove(&p.0); }
        Ok(ok)
    }
    pub fn list_pages(&self) -> Vec<PageHandle> {
        let mut v: Vec<_> = self.pages.keys().map(|k| PageHandle(*k)).collect();
        v.sort_by_key(|h| h.0); v
    }
    pub fn activate_page(&mut self, p: PageHandle) -> Result<(), EmbedError> { self.activate(p) }
    pub fn page_context(&self, p: PageHandle) -> Result<ContextHandle, EmbedError> {
        self.pages.get(&p.0).map(|v| ContextHandle(v.1))
            .ok_or_else(|| EmbedError("unknown page handle".into()))
    }

    pub fn navigate(&mut self, p: PageHandle, url: &str) -> Result<String, EmbedError> {
        self.activate(p)?;
        self.engine.navigate(url).map_err(|e| EmbedError(e.to_string()))
    }
    pub fn load_html(&mut self, p: PageHandle, url: &str, html: &str) -> Result<(), EmbedError> {
        self.activate(p)?;
        self.engine.load_html(url, html);
        Ok(())
    }
    pub fn reload(&mut self, p: PageHandle) -> Result<String, EmbedError> {
        self.activate(p)?;
        self.engine.reload_with_loader(crate::mint_loader_id()).map_err(EmbedError)
    }
    pub fn title(&mut self, p: PageHandle) -> Result<String, EmbedError> {
        self.activate(p)?; Ok(self.engine.document_title())
    }
    pub fn url(&mut self, p: PageHandle) -> Result<String, EmbedError> {
        self.activate(p)?; Ok(self.engine.browser().active_tab().url.clone())
    }
    pub fn text(&mut self, p: PageHandle) -> Result<String, EmbedError> {
        self.activate(p)?; Ok(self.engine.text_content().unwrap_or_default())
    }
    pub fn html(&mut self, p: PageHandle) -> Result<String, EmbedError> {
        self.activate(p)?; Ok(self.engine.outer_html().unwrap_or_default())
    }
    pub fn evaluate(&mut self, p: PageHandle, source: &str) -> Result<EmbedValue, EmbedError> {
        self.activate(p)?;
        match self.engine.evaluate_js(source) {
            Ok(JsValue::Bool(b)) => Ok(EmbedValue::Bool(b)),
            Ok(JsValue::Number(n)) => Ok(EmbedValue::Number(n)),
            Ok(JsValue::String(s)) | Ok(JsValue::BigInt(s)) => Ok(EmbedValue::String(s)),
            Ok(_) => Ok(EmbedValue::Null),
            Err(e) => err(e.message),
        }
    }
    pub fn query_text(&mut self, p: PageHandle, selector: &str) -> Result<Option<String>, EmbedError> {
        let js = format!("document.querySelector({})?.textContent ?? null",
            serde_json::to_string(selector).unwrap());
        match self.evaluate(p, &js)? {
            EmbedValue::String(s) => Ok(Some(s)),
            _ => Ok(None),
        }
    }
    pub fn click(&mut self, p: PageHandle, selector: &str) -> Result<bool, EmbedError> {
        let js = format!("(()=>{{const e=document.querySelector({});if(!e)return false;e.click();return true}})()",
            serde_json::to_string(selector).unwrap());
        Ok(self.evaluate(p, &js)? == EmbedValue::Bool(true))
    }
    pub fn set_viewport(&mut self, width: f32, height: f32) { self.engine.resize(width, height); }
    pub fn viewport(&self) -> (f32, f32) { let v = self.engine.viewport(); (v.width, v.height) }
    pub fn screenshot_png(&mut self, p: PageHandle) -> Result<Vec<u8>, EmbedError> {
        self.activate(p)?;
        let (w, h) = self.viewport();
        self.engine.composite_png(w, h).ok_or_else(|| EmbedError("no rasterizer".into()))
    }
    pub fn print_pdf(&mut self, p: PageHandle) -> Result<Vec<u8>, EmbedError> {
        self.activate(p)?;
        self.engine.print_pdf(21.0, 29.7, 1.0, 1.0)
            .ok_or_else(|| EmbedError("no rasterizer".into()))
    }
    pub fn cookies(&self, c: ContextHandle) -> Result<Vec<EmbedCookie>, EmbedError> {
        let id = self.ctx_id(c)?;
        Ok(self.engine.cookies_for_context(&id).map_err(EmbedError)?
            .into_iter().map(|v| EmbedCookie {
                name: v.name, value: v.value, domain: v.domain.unwrap_or_default(),
            }).collect())
    }
    pub fn set_cookie(&mut self, c: ContextHandle, cookie: EmbedCookie) -> Result<(), EmbedError> {
        let id = self.ctx_id(c)?;
        self.engine.set_cookies_for_context(&id, vec![CookieInput {
            name: cookie.name, value: cookie.value,
            domain: Some(cookie.domain), host_only: false, path: "/".into(),
            expires: None, secure: false, http_only: false, same_site: None,
        }]).map_err(EmbedError)
    }
    pub fn clear_cookies(&mut self, c: ContextHandle) -> Result<(), EmbedError> {
        let id = self.ctx_id(c)?;
        self.engine.clear_cookies_for_context(&id).map_err(EmbedError)
    }
    pub fn console_messages(&mut self, p: PageHandle) -> Result<Vec<String>, EmbedError> {
        self.activate(p)?;
        Ok(self.engine.console_logs().into_iter().map(|e| e.message).collect())
    }
    pub fn script_errors(&mut self, p: PageHandle) -> Result<Vec<String>, EmbedError> {
        self.activate(p)?;
        Ok(self.engine.script_errors().into_iter().map(|e| e.message).collect())
    }
    pub fn tick(&mut self) { self.engine.tick_js(std::time::Instant::now()); }
    pub fn set_scripts_enabled(&mut self, enabled: bool) { self.engine.set_scripts_enabled(enabled); }
    pub fn scripts_enabled(&self) -> bool { self.engine.scripts_enabled() }
    pub fn last_status(&self) -> Option<u16> { self.engine.last_http_status() }
}
impl Default for Embed { fn default() -> Self { Self::new() } }
