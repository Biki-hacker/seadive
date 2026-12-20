use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use seadive_core::{DesktopError, Rect, UiElementInfo, UiQuery, UiTargetRef, UiTreeNode, WindowId};
use windows::Win32::Foundation::{LPARAM, RPC_E_CHANGED_MODE, S_FALSE, S_OK, VARIANT_BOOL, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    SAFEARRAY,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElemsize,
    SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{VARIANT, VT_ARRAY, VT_BOOL, VT_BSTR, VT_I4, VariantClear};
use windows::Win32::UI::Accessibility::{
    AutomationElementMode_Full, AutomationElementMode_None, CUIAutomation, IUIAutomation,
    IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationInvokePattern, IUIAutomationSelectionItemPattern, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, TreeScope_Subtree, UIA_AutomationIdPropertyId,
    UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_CONTROLTYPE_ID,
    UIA_CheckBoxControlTypeId, UIA_ClassNamePropertyId, UIA_ComboBoxControlTypeId,
    UIA_ControlTypePropertyId, UIA_CustomControlTypeId, UIA_DataItemControlTypeId,
    UIA_DocumentControlTypeId, UIA_E_ELEMENTNOTAVAILABLE, UIA_EditControlTypeId,
    UIA_GroupControlTypeId, UIA_HasKeyboardFocusPropertyId, UIA_HyperlinkControlTypeId,
    UIA_ImageControlTypeId, UIA_InvokePatternId, UIA_IsEnabledPropertyId,
    UIA_IsOffscreenPropertyId, UIA_ListItemControlTypeId, UIA_LocalizedControlTypePropertyId,
    UIA_MenuItemControlTypeId, UIA_NamePropertyId, UIA_PaneControlTypeId, UIA_ProcessIdPropertyId,
    UIA_RadioButtonControlTypeId, UIA_RuntimeIdPropertyId, UIA_SelectionItemPatternId,
    UIA_SliderControlTypeId, UIA_SplitButtonControlTypeId, UIA_TabItemControlTypeId,
    UIA_TreeItemControlTypeId, UIA_ValuePatternId, UIA_WindowControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_NULL};
use windows::core::{BSTR, Interface};

use crate::cpu::pin_current_thread_to_p_cores;
use crate::window::validate_window;

const UIA_STALE_HRESULT: i32 = UIA_E_ELEMENTNOTAVAILABLE as i32;
// UIA_E_TIMEOUT (0x80131505) and Win32 HRESULT_FROM_WIN32(ERROR_TIMEOUT) (0x800705B4).
const UIA_TIMEOUT_HRESULT: i32 = 0x8013_1505_u32 as i32;
const WIN32_ERROR_TIMEOUT_HRESULT: i32 = 0x8007_05B4_u32 as i32;
const UIA_CALL_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_UIA_RESULTS_CAP: usize = 512;

struct ComMtaGuard {
    should_uninit: bool,
}

impl ComMtaGuard {
    fn init() -> Result<Self, DesktopError> {
        // SAFETY: Initializing COM as MTA on a dedicated non-UI worker thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(DesktopError::PlatformError {
                operation: "CoInitializeEx",
                detail: format!("HRESULT 0x{:08X}", hr.0 as u32),
            })
        }
    }
}

impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Matches the successful `CoInitializeEx` on this exact worker thread.
            unsafe { CoUninitialize() };
        }
    }
}

struct OwnedVariant(VARIANT);

impl OwnedVariant {
    fn from_bstr(value: &str) -> Self {
        let mut variant = VARIANT::default();
        // SAFETY: Constructing a `VT_BSTR` VARIANT whose ownership transfers to `OwnedVariant`.
        unsafe {
            let inner = &mut *variant.Anonymous.Anonymous;
            inner.vt = VT_BSTR;
            inner.Anonymous.bstrVal = ManuallyDrop::new(BSTR::from(value));
        }
        Self(variant)
    }

    fn from_i32(value: i32) -> Self {
        let mut variant = VARIANT::default();
        // SAFETY: Constructing a `VT_I4` VARIANT on stack memory.
        unsafe {
            let inner = &mut *variant.Anonymous.Anonymous;
            inner.vt = VT_I4;
            inner.Anonymous.lVal = value;
        }
        Self(variant)
    }

    fn from_bool(value: bool) -> Self {
        let mut variant = VARIANT::default();
        // SAFETY: Constructing a `VT_BOOL` VARIANT on stack memory.
        unsafe {
            let inner = &mut *variant.Anonymous.Anonymous;
            inner.vt = VT_BOOL;
            inner.Anonymous.boolVal = VARIANT_BOOL::from(value);
        }
        Self(variant)
    }
}

impl Drop for OwnedVariant {
    fn drop(&mut self) {
        // SAFETY: Releases any owned BSTR/COM payload stored inside `VARIANT`.
        unsafe {
            let _ = VariantClear(&mut self.0);
        }
    }
}

struct OwnedSafeArray(*mut SAFEARRAY);

unsafe fn safe_array_to_i32_vec(sa: *mut SAFEARRAY) -> Vec<i32> {
    if sa.is_null() {
        return Vec::new();
    }
    // SAFETY: Validating 1D `i32` SAFEARRAY bounds before accessing data.
    unsafe {
        if SafeArrayGetDim(sa) != 1 || SafeArrayGetElemsize(sa) != size_of::<i32>() as u32 {
            return Vec::new();
        }
        let Ok(lbound) = SafeArrayGetLBound(sa, 1) else {
            return Vec::new();
        };
        let Ok(ubound) = SafeArrayGetUBound(sa, 1) else {
            return Vec::new();
        };
        let span = i64::from(ubound) - i64::from(lbound) + 1;
        let Ok(count) = usize::try_from(span) else {
            return Vec::new();
        };
        if count == 0 {
            return Vec::new();
        }
        let mut data_ptr = std::ptr::null_mut();
        if SafeArrayAccessData(sa, &mut data_ptr).is_err() || data_ptr.is_null() {
            return Vec::new();
        }
        let slice = std::slice::from_raw_parts(data_ptr.cast::<i32>(), count);
        let out = slice.to_vec();
        let _ = SafeArrayUnaccessData(sa);
        out
    }
}

impl OwnedSafeArray {
    fn to_i32_vec(&self) -> Vec<i32> {
        // SAFETY: `self.0` is an owned SAFEARRAY returned by `GetRuntimeId`.
        unsafe { safe_array_to_i32_vec(self.0) }
    }
}

impl Drop for OwnedSafeArray {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Destroys the SAFEARRAY allocated by UI Automation `GetRuntimeId`.
            unsafe {
                let _ = SafeArrayDestroy(self.0);
            }
        }
    }
}

struct UiaWorkerCtx {
    uia: IUIAutomation,
    walker: IUIAutomationTreeWalker,
    tree_cache: IUIAutomationCacheRequest,
    read_cache: IUIAutomationCacheRequest,
    interactive_cond: IUIAutomationCondition,
}

fn build_interactive_condition(
    uia: &IUIAutomation,
) -> Result<IUIAutomationCondition, DesktopError> {
    let types = [
        UIA_ButtonControlTypeId,
        UIA_CheckBoxControlTypeId,
        UIA_ComboBoxControlTypeId,
        UIA_EditControlTypeId,
        UIA_HyperlinkControlTypeId,
        UIA_ImageControlTypeId,
        UIA_ListItemControlTypeId,
        UIA_MenuItemControlTypeId,
        UIA_RadioButtonControlTypeId,
        UIA_SliderControlTypeId,
        UIA_SplitButtonControlTypeId,
        UIA_TabItemControlTypeId,
        UIA_TreeItemControlTypeId,
        UIA_DocumentControlTypeId,
        UIA_DataItemControlTypeId,
    ];
    let mut iter = types.into_iter();
    let Some(first) = iter.next() else {
        // SAFETY: Fallback catch-all condition on MTA worker thread.
        return unsafe { uia.CreateTrueCondition() }
            .map_err(|e| map_uia_err("CreateTrueCondition", e));
    };
    let v0 = OwnedVariant::from_i32(first.0);
    let mut combined = unsafe { uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &v0.0) }
        .map_err(|e| map_uia_err("CreatePropertyCondition(ControlType)", e))?;
    for ct in iter {
        let v = OwnedVariant::from_i32(ct.0);
        let next = unsafe { uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &v.0) }
            .map_err(|e| map_uia_err("CreatePropertyCondition(ControlType)", e))?;
        combined = unsafe { uia.CreateOrCondition(&combined, &next) }
            .map_err(|e| map_uia_err("CreateOrCondition", e))?;
    }
    // Filter offscreen/virtualized descendants in-tree to match `extract_cached_tree_candidate`.
    let not_offscreen_val = OwnedVariant::from_bool(false);
    let not_offscreen =
        unsafe { uia.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &not_offscreen_val.0) }
            .map_err(|e| map_uia_err("CreatePropertyCondition(IsOffscreen)", e))?;
    unsafe { uia.CreateAndCondition(&combined, &not_offscreen) }
        .map_err(|e| map_uia_err("CreateAndCondition", e))
}

fn build_element_cache_request(
    uia: &IUIAutomation,
    full_element: bool,
) -> Result<IUIAutomationCacheRequest, DesktopError> {
    // SAFETY: Configuring `IUIAutomationCacheRequest` on its owning MTA worker thread.
    unsafe {
        let req = uia
            .CreateCacheRequest()
            .map_err(|e| map_uia_err("CreateCacheRequest", e))?;
        let control_cond = uia
            .ControlViewCondition()
            .map_err(|e| map_uia_err("ControlViewCondition", e))?;
        req.SetTreeFilter(&control_cond)
            .map_err(|e| map_uia_err("SetTreeFilter", e))?;
        req.SetAutomationElementMode(if full_element {
            AutomationElementMode_Full
        } else {
            AutomationElementMode_None
        })
        .map_err(|e| map_uia_err("SetAutomationElementMode", e))?;
        for prop in [
            UIA_NamePropertyId,
            UIA_AutomationIdPropertyId,
            UIA_ClassNamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_LocalizedControlTypePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_IsEnabledPropertyId,
            UIA_IsOffscreenPropertyId,
            UIA_HasKeyboardFocusPropertyId,
            UIA_ProcessIdPropertyId,
            UIA_RuntimeIdPropertyId,
        ] {
            req.AddProperty(prop)
                .map_err(|e| map_uia_err("CacheRequest::AddProperty", e))?;
        }
        Ok(req)
    }
}

enum UiaCommand {
    RootElementName {
        reply: mpsc::SyncSender<Result<String, DesktopError>>,
    },
    FocusedElement {
        reply: mpsc::SyncSender<Result<UiElementInfo, DesktopError>>,
    },
    FindElements {
        window: WindowId,
        query: UiQuery,
        reply: mpsc::SyncSender<Result<Vec<UiElementInfo>, DesktopError>>,
    },
    ShallowTree {
        window: WindowId,
        max_depth: usize,
        max_nodes: usize,
        reply: mpsc::SyncSender<Result<Vec<UiTreeNode>, DesktopError>>,
    },
    Invoke {
        target: UiTargetRef,
        reply: mpsc::SyncSender<Result<UiElementInfo, DesktopError>>,
    },
    SetValue {
        target: UiTargetRef,
        value: String,
        reply: mpsc::SyncSender<Result<UiElementInfo, DesktopError>>,
    },
    GetValue {
        target: UiTargetRef,
        reply: mpsc::SyncSender<Result<String, DesktopError>>,
    },
    Select {
        target: UiTargetRef,
        reply: mpsc::SyncSender<Result<UiElementInfo, DesktopError>>,
    },
}

struct QueuedUiaCommand {
    deadline: Instant,
    cmd: UiaCommand,
}

// Keep one persistent COM MTA worker alive for the process lifetime to avoid repeated
// COM/UIA initialization and thread teardown hangs when an application is unresponsive.
static UIA_WORKER: OnceLock<Result<mpsc::SyncSender<QueuedUiaCommand>, String>> = OnceLock::new();

fn uia_worker() -> Result<&'static mpsc::SyncSender<QueuedUiaCommand>, DesktopError> {
    crate::dpi::enable_per_monitor_v2_dpi();
    let entry = UIA_WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<QueuedUiaCommand>(32);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let spawn_res = std::thread::Builder::new()
            .name("seadive-uia".to_string())
            .spawn(move || {
                pin_current_thread_to_p_cores(true);
                let _com = match ComMtaGuard::init() {
                    Ok(guard) => guard,
                    Err(err) => {
                        let _ = init_tx.send(Err(err.to_string()));
                        return;
                    }
                };

                // SAFETY: Creating `CUIAutomation` and cached `IUIAutomationCacheRequest`s on MTA thread.
                let uia: IUIAutomation =
                    match unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) } {
                        Ok(instance) => instance,
                        Err(err) => {
                            let _ = init_tx.send(Err(format!(
                                "CoCreateInstance(CUIAutomation) failed: {err}"
                            )));
                            return;
                        }
                    };
                // Bound cross-process UIA timeouts so one hung app cannot wedge the worker indefinitely.
                if let Ok(uia2) = uia.cast::<IUIAutomation2>() {
                    // SAFETY: `uia2` lives on this MTA worker thread.
                    unsafe {
                        let _ = uia2.SetConnectionTimeout(2_000);
                        let _ = uia2.SetTransactionTimeout(2_000);
                    }
                }
                let walker = match unsafe { uia.ControlViewWalker() } {
                    Ok(w) => w,
                    Err(err) => {
                        let _ = init_tx.send(Err(format!("ControlViewWalker failed: {err}")));
                        return;
                    }
                };
                let tree_cache = match build_element_cache_request(&uia, true) {
                    Ok(c) => c,
                    Err(err) => {
                        let _ = init_tx.send(Err(err.to_string()));
                        return;
                    }
                };
                let read_cache = match build_element_cache_request(&uia, false) {
                    Ok(c) => c,
                    Err(err) => {
                        let _ = init_tx.send(Err(err.to_string()));
                        return;
                    }
                };
                let interactive_cond = match build_interactive_condition(&uia) {
                    Ok(c) => c,
                    Err(err) => {
                        let _ = init_tx.send(Err(err.to_string()));
                        return;
                    }
                };
                let ctx = UiaWorkerCtx {
                    uia,
                    walker,
                    tree_cache,
                    read_cache,
                    interactive_cond,
                };

                if init_tx.send(Ok(())).is_err() {
                    return;
                }

                while let Ok(item) = rx.recv() {
                    if Instant::now() >= item.deadline {
                        continue;
                    }
                    handle_command(&ctx, item.cmd);
                }
            });
        if let Err(err) = spawn_res {
            return Err(format!("failed to spawn seadive-uia worker: {err}"));
        }
        match init_rx.recv() {
            Ok(Ok(())) => Ok(tx),
            Ok(Err(reason)) => Err(reason),
            Err(_) => Err("UIA worker exited before initialization completed".to_string()),
        }
    });
    entry
        .as_ref()
        .map_err(|detail| DesktopError::PlatformError {
            operation: "UiaClient::connect",
            detail: detail.clone(),
        })
}

/// Thread-safe handle to a dedicated COM MTA UI Automation worker thread.
#[derive(Clone)]
pub struct UiaClient {
    tx: mpsc::SyncSender<QueuedUiaCommand>,
}

impl UiaClient {
    /// Connects to Microsoft UI Automation on the process-wide dedicated MTA worker thread.
    pub fn connect() -> Result<Self, DesktopError> {
        Ok(Self {
            tx: uia_worker()?.clone(),
        })
    }

    fn call<T>(
        &self,
        build: impl FnOnce(mpsc::SyncSender<Result<T, DesktopError>>) -> UiaCommand,
    ) -> Result<T, DesktopError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        let item = QueuedUiaCommand {
            deadline: Instant::now() + UIA_CALL_TIMEOUT,
            cmd: build(reply_tx),
        };
        match self.tx.try_send(item) {
            Ok(()) => {}
            Err(mpsc::TrySendError::Full(_)) => {
                return Err(DesktopError::PlatformError {
                    operation: "UiaClient::call",
                    detail: "UIA worker queue is full (target application may be unresponsive)"
                        .to_string(),
                });
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                return Err(DesktopError::PlatformError {
                    operation: "UiaClient::call",
                    detail: "UIA worker channel closed".to_string(),
                });
            }
        }

        match reply_rx.recv_timeout(UIA_CALL_TIMEOUT) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(DesktopError::PlatformError {
                operation: "UiaClient::call",
                detail: format!(
                    "UI Automation call timed out after {} ms (target application may be unresponsive)",
                    UIA_CALL_TIMEOUT.as_millis()
                ),
            }),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(DesktopError::PlatformError {
                operation: "UiaClient::call",
                detail: "UIA worker dropped response".to_string(),
            }),
        }
    }

    /// Reads the UIA desktop root element's accessible name.
    pub fn root_element_name(&self) -> Result<String, DesktopError> {
        self.call(|reply| UiaCommand::RootElementName { reply })
    }

    /// Returns metadata for the currently focused UI element across the desktop.
    pub fn focused_element(&self) -> Result<UiElementInfo, DesktopError> {
        self.call(|reply| UiaCommand::FocusedElement { reply })
    }

    /// Queries targeted elements inside `window` bounded by `query.max_results`.
    pub fn find_elements(
        &self,
        window: WindowId,
        query: &UiQuery,
    ) -> Result<Vec<UiElementInfo>, DesktopError> {
        self.call(|reply| UiaCommand::FindElements {
            window,
            query: query.clone(),
            reply,
        })
    }

    /// Walks the UIA Control View subtree of `window` up to `max_depth` and `max_nodes`.
    pub fn shallow_tree(
        &self,
        window: WindowId,
        max_depth: usize,
        max_nodes: usize,
    ) -> Result<Vec<UiTreeNode>, DesktopError> {
        self.call(|reply| UiaCommand::ShallowTree {
            window,
            max_depth,
            max_nodes,
            reply,
        })
    }

    /// Invokes a button/control via `IUIAutomationInvokePattern`, re-resolving if stale.
    pub fn invoke(&self, target: &UiTargetRef) -> Result<UiElementInfo, DesktopError> {
        self.call(|reply| UiaCommand::Invoke {
            target: target.clone(),
            reply,
        })
    }

    /// Sets text/value on a control via `IUIAutomationValuePattern`, re-resolving if stale.
    pub fn set_value(
        &self,
        target: &UiTargetRef,
        value: &str,
    ) -> Result<UiElementInfo, DesktopError> {
        self.call(|reply| UiaCommand::SetValue {
            target: target.clone(),
            value: value.to_string(),
            reply,
        })
    }

    /// Reads the current value from `IUIAutomationValuePattern`.
    pub fn get_value(&self, target: &UiTargetRef) -> Result<String, DesktopError> {
        self.call(|reply| UiaCommand::GetValue {
            target: target.clone(),
            reply,
        })
    }

    /// Selects an item via `IUIAutomationSelectionItemPattern`, re-resolving if stale.
    pub fn select(&self, target: &UiTargetRef) -> Result<UiElementInfo, DesktopError> {
        self.call(|reply| UiaCommand::Select {
            target: target.clone(),
            reply,
        })
    }
}

fn handle_command(ctx: &UiaWorkerCtx, cmd: UiaCommand) {
    match cmd {
        UiaCommand::RootElementName { reply } => {
            let _ = reply.send(read_root_name(&ctx.uia));
        }
        UiaCommand::FocusedElement { reply } => {
            let _ = reply.send(read_focused_element(ctx));
        }
        UiaCommand::FindElements {
            window,
            query,
            reply,
        } => {
            let _ = reply.send(find_elements_in_window(ctx, window, &query));
        }
        UiaCommand::ShallowTree {
            window,
            max_depth,
            max_nodes,
            reply,
        } => {
            let _ = reply.send(walk_shallow_tree(ctx, window, max_depth, max_nodes));
        }
        UiaCommand::Invoke { target, reply } => {
            let res = execute_with_stale_retry(ctx, &target, invoke_element, true);
            let _ = reply.send(res);
        }
        UiaCommand::SetValue {
            target,
            value,
            reply,
        } => {
            let _ = reply.send(execute_with_stale_retry(
                ctx,
                &target,
                |el| set_element_value(el, &value),
                false,
            ));
        }
        UiaCommand::GetValue { target, reply } => {
            let _ = reply.send(read_element_value(ctx, &target));
        }
        UiaCommand::Select { target, reply } => {
            let _ = reply.send(execute_with_stale_retry(
                ctx,
                &target,
                select_element,
                false,
            ));
        }
    }
}

fn map_uia_err(op: &'static str, err: windows::core::Error) -> DesktopError {
    if err.code().0 == UIA_STALE_HRESULT {
        DesktopError::StaleElement {
            detail: err.to_string(),
        }
    } else {
        DesktopError::PlatformError {
            operation: op,
            detail: err.to_string(),
        }
    }
}

fn bstr_to_string(bstr: &BSTR) -> String {
    String::from_utf16_lossy(bstr)
}

fn read_root_name(uia: &IUIAutomation) -> Result<String, DesktopError> {
    // SAFETY: `uia` lives on its owning MTA worker thread.
    let root = unsafe { uia.GetRootElement() }.map_err(|e| map_uia_err("GetRootElement", e))?;
    // SAFETY: `root` is a valid `IUIAutomationElement`.
    let name = unsafe { root.CurrentName() }.map_err(|e| map_uia_err("CurrentName", e))?;
    Ok(bstr_to_string(&name))
}

fn read_focused_element(ctx: &UiaWorkerCtx) -> Result<UiElementInfo, DesktopError> {
    // SAFETY: Single cross-process COM call retrieving all focused-element properties via `read_cache`.
    let el = unsafe { ctx.uia.GetFocusedElementBuildCache(&ctx.read_cache) }.map_err(|e| {
        DesktopError::ElementUnavailable {
            detail: e.to_string(),
        }
    })?;
    extract_cached_element_info(&el)
}

fn root_for_window(
    uia: &IUIAutomation,
    window: WindowId,
) -> Result<IUIAutomationElement, DesktopError> {
    let hwnd = validate_window(window)?;
    // SAFETY: `hwnd` was validated by `IsWindow` and `uia` is on its MTA thread.
    unsafe { uia.ElementFromHandle(hwnd) }.map_err(|e| DesktopError::ElementUnavailable {
        detail: format!("ElementFromHandle({window}): {e}"),
    })
}

fn build_condition(
    uia: &IUIAutomation,
    query: &UiQuery,
) -> Result<IUIAutomationCondition, DesktopError> {
    let mut parts: Vec<IUIAutomationCondition> = Vec::new();

    if let Some(name) = query
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let v = OwnedVariant::from_bstr(name);
        // SAFETY: `v.0` is a valid `VT_BSTR` VARIANT owned across the call.
        let cond = unsafe { uia.CreatePropertyCondition(UIA_NamePropertyId, &v.0) }
            .map_err(|e| map_uia_err("CreatePropertyCondition(Name)", e))?;
        parts.push(cond);
    }

    if let Some(automation_id) = query
        .automation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let v = OwnedVariant::from_bstr(automation_id);
        // SAFETY: `v.0` is a valid `VT_BSTR` VARIANT owned across the call.
        let cond = unsafe { uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &v.0) }
            .map_err(|e| map_uia_err("CreatePropertyCondition(AutomationId)", e))?;
        parts.push(cond);
    }

    if let Some(control_type) = query.control_type {
        let v = OwnedVariant::from_i32(control_type);
        // SAFETY: `v.0` is a valid `VT_I4` VARIANT owned across the call.
        let cond = unsafe { uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &v.0) }
            .map_err(|e| map_uia_err("CreatePropertyCondition(ControlType)", e))?;
        parts.push(cond);
    }

    let mut iter = parts.into_iter();
    let Some(mut combined) = iter.next() else {
        // SAFETY: Creating a catch-all condition when no filter fields were specified.
        return unsafe { uia.CreateTrueCondition() }
            .map_err(|e| map_uia_err("CreateTrueCondition", e));
    };

    for next in iter {
        // SAFETY: Both conditions were created by `uia` on this same MTA thread.
        combined = unsafe { uia.CreateAndCondition(&combined, &next) }
            .map_err(|e| map_uia_err("CreateAndCondition", e))?;
    }

    Ok(combined)
}

fn alt_apostrophe_query(query: &UiQuery) -> Option<UiQuery> {
    if query
        .automation_id
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return None;
    }
    let name = query.name.as_deref()?;
    let alt = if name.contains('\'') {
        name.replace('\'', "\u{2019}")
    } else if name.contains('\u{2019}') {
        name.replace('\u{2019}', "'")
    } else {
        return None;
    };
    let mut alt_query = query.clone();
    alt_query.name = Some(alt);
    Some(alt_query)
}

fn find_raw_elements(
    ctx: &UiaWorkerCtx,
    window: WindowId,
    query: &UiQuery,
) -> Result<Vec<IUIAutomationElement>, DesktopError> {
    let candidates = find_raw_elements_exact(ctx, window, query)?;
    if !candidates.is_empty() {
        return Ok(candidates);
    }
    if let Some(alt_query) = alt_apostrophe_query(query) {
        return find_raw_elements_exact(ctx, window, &alt_query);
    }
    Ok(candidates)
}

fn find_raw_elements_exact(
    ctx: &UiaWorkerCtx,
    window: WindowId,
    query: &UiQuery,
) -> Result<Vec<IUIAutomationElement>, DesktopError> {
    let root = root_for_window(&ctx.uia, window)?;
    let cond = build_condition(&ctx.uia, query)?;
    let cap = query.max_results.clamp(1, MAX_UIA_RESULTS_CAP);

    // SAFETY: `FindAllBuildCache` with `tree_cache` prefetches RuntimeId + element metadata in 1 IPC
    // while keeping full COM proxies for `GetCurrentPatternAs`.
    let arr = unsafe { root.FindAllBuildCache(TreeScope_Subtree, &cond, &ctx.tree_cache) }
        .map_err(|e| map_uia_err("FindAllBuildCache", e))?;
    // SAFETY: `arr` is a valid `IUIAutomationElementArray`.
    let len = unsafe { arr.Length() }.map_err(|e| map_uia_err("ElementArray::Length", e))?;

    let mut out = Vec::with_capacity((len as usize).min(cap));
    for i in 0..len {
        if out.len() >= cap {
            break;
        }
        // SAFETY: `i` is in `0..len`.
        let el =
            unsafe { arr.GetElement(i) }.map_err(|e| map_uia_err("ElementArray::GetElement", e))?;
        out.push(el);
    }
    Ok(out)
}

fn find_elements_in_window(
    ctx: &UiaWorkerCtx,
    window: WindowId,
    query: &UiQuery,
) -> Result<Vec<UiElementInfo>, DesktopError> {
    let infos = find_elements_in_window_exact(ctx, window, query)?;
    if !infos.is_empty() {
        return Ok(infos);
    }
    if let Some(alt_query) = alt_apostrophe_query(query) {
        return find_elements_in_window_exact(ctx, window, &alt_query);
    }
    Ok(infos)
}

fn find_elements_in_window_exact(
    ctx: &UiaWorkerCtx,
    window: WindowId,
    query: &UiQuery,
) -> Result<Vec<UiElementInfo>, DesktopError> {
    let root = root_for_window(&ctx.uia, window)?;
    let cond = build_condition(&ctx.uia, query)?;
    let cap = query.max_results.clamp(1, MAX_UIA_RESULTS_CAP);

    // SAFETY: Single `FindAllBuildCache` round-trip prefetches all properties without per-node IPC.
    let arr = unsafe { root.FindAllBuildCache(TreeScope_Subtree, &cond, &ctx.read_cache) }
        .map_err(|e| map_uia_err("FindAllBuildCache", e))?;
    // SAFETY: `arr` is a valid `IUIAutomationElementArray`.
    let len = unsafe { arr.Length() }.map_err(|e| map_uia_err("ElementArray::Length", e))?;

    let mut infos = Vec::with_capacity((len as usize).min(cap));
    for i in 0..len {
        if infos.len() >= cap {
            break;
        }
        // SAFETY: `i` is in `0..len`.
        let el =
            unsafe { arr.GetElement(i) }.map_err(|e| map_uia_err("ElementArray::GetElement", e))?;
        if let Ok(info) = extract_cached_element_info(&el) {
            infos.push(info);
        }
    }
    Ok(infos)
}

fn walk_shallow_tree(
    ctx: &UiaWorkerCtx,
    window: WindowId,
    max_depth: usize,
    max_nodes: usize,
) -> Result<Vec<UiTreeNode>, DesktopError> {
    if max_nodes == 0 {
        return Ok(Vec::new());
    }
    let hwnd = validate_window(window)?;
    // Fast path: single cross-process `FindAllBuildCache` query for interactive controls avoids
    // per-node `GetFirstChild`/`GetNextSibling` IPC round-trips across deep WinUI/Chromium trees.
    if let Ok(root) = unsafe { ctx.uia.ElementFromHandle(hwnd) } {
        match unsafe {
            root.FindAllBuildCache(TreeScope_Subtree, &ctx.interactive_cond, &ctx.read_cache)
        } {
            Ok(arr) => {
                if let Ok(len) = unsafe { arr.Length() } {
                    let mut fast = Vec::with_capacity((len as usize).min(max_nodes));
                    for i in 0..len {
                        if fast.len() >= max_nodes {
                            break;
                        }
                        let Ok(el) = (unsafe { arr.GetElement(i) }) else {
                            continue;
                        };
                        if let Ok(info) = extract_cached_tree_candidate(&el, 1) {
                            fast.push(UiTreeNode {
                                element: info,
                                depth: 1,
                            });
                        }
                    }
                    if !fast.is_empty() {
                        return Ok(fast);
                    }
                }
            }
            Err(err) => {
                let hr = err.code().0;
                if hr == UIA_TIMEOUT_HRESULT || hr == WIN32_ERROR_TIMEOUT_HRESULT {
                    return Err(map_uia_err("FindAllBuildCache", err));
                }
            }
        }
    }
    walk_shallow_tree_bfs(ctx, hwnd, max_depth, max_nodes)
}

fn walk_shallow_tree_bfs(
    ctx: &UiaWorkerCtx,
    hwnd: windows::Win32::Foundation::HWND,
    max_depth: usize,
    max_nodes: usize,
) -> Result<Vec<UiTreeNode>, DesktopError> {
    // SAFETY: `ElementFromHandleBuildCache` + `Get*BuildCache` prefetch all node metadata in 1 IPC per edge.
    let root = unsafe { ctx.uia.ElementFromHandleBuildCache(hwnd, &ctx.tree_cache) }
        .map_err(|e| map_uia_err("ElementFromHandleBuildCache", e))?;

    let mut out = Vec::with_capacity(max_nodes);
    let max_visits = max_nodes.saturating_mul(20).clamp(160, 2048);
    let deadline = Instant::now() + Duration::from_millis(220);
    let mut visits = 0usize;
    let mut queue = VecDeque::with_capacity(64);
    queue.push_back((root, 0usize));

    while let Some((node, depth)) = queue.pop_front() {
        if out.len() >= max_nodes || visits >= max_visits || Instant::now() >= deadline {
            break;
        }
        visits += 1;

        // Fast visibility + identity pre-check from prefetched cache avoids ClassName BSTR and
        // RuntimeId SAFEARRAY allocations for filtered/invisible layout nodes while preserving child walk.
        if let Ok(info) = extract_cached_tree_candidate(&node, depth) {
            out.push(UiTreeNode {
                element: info,
                depth,
            });
        }
        if depth >= max_depth || out.len() >= max_nodes {
            continue;
        }

        // Leaf nodes at `max_depth` never walk children, so `read_cache` skips full COM proxy allocation.
        let child_cache = if depth + 1 >= max_depth {
            &ctx.read_cache
        } else {
            &ctx.tree_cache
        };
        // SAFETY: `ctx.walker` and `child_cache` execute on the owning MTA UIA worker thread.
        let mut child = unsafe {
            ctx.walker
                .GetFirstChildElementBuildCache(&node, child_cache)
        }
        .ok();
        while let Some(current) = child {
            if out.len() >= max_nodes || visits >= max_visits || Instant::now() >= deadline {
                break;
            }
            // SAFETY: `current` is a valid sibling element.
            child = unsafe {
                ctx.walker
                    .GetNextSiblingElementBuildCache(&current, child_cache)
            }
            .ok();
            // Move `current` directly into the queue after fetching its sibling, avoiding AddRef/Release.
            queue.push_back((current, depth + 1));
        }
    }
    Ok(out)
}

fn resolve_target_element(
    ctx: &UiaWorkerCtx,
    target: &UiTargetRef,
    prefer_runtime_id: bool,
) -> Result<IUIAutomationElement, DesktopError> {
    let candidates = find_raw_elements(ctx, target.window, &target.fallback_query)?;
    if candidates.is_empty() {
        return Err(DesktopError::ElementUnavailable {
            detail: format!(
                "no UI element matched query in window {} (name={:?}, automation_id={:?}, control_type={:?})",
                target.window,
                target.fallback_query.name,
                target.fallback_query.automation_id,
                target.fallback_query.control_type
            ),
        });
    }

    if prefer_runtime_id && !target.runtime_id.is_empty() {
        for el in &candidates {
            if read_cached_runtime_id(el) == target.runtime_id {
                return Ok(el.clone());
            }
        }
        if candidates.len() > 1 {
            return Err(DesktopError::StaleElement {
                detail: format!(
                    "target runtime_id {:?} no longer matches among {} ambiguous candidates",
                    target.runtime_id,
                    candidates.len()
                ),
            });
        }
    }

    candidates
        .into_iter()
        .next()
        .ok_or_else(|| DesktopError::ElementUnavailable {
            detail: "no matching UI element available".to_string(),
        })
}

fn flush_window_queue(window: WindowId) {
    if let Ok(hwnd) = validate_window(window) {
        // SAFETY: `hwnd` was validated; `WM_NULL` with `SMTO_ABORTIFHUNG` (50 ms) flushes queued
        // `BM_CLICK -> WM_COMMAND` notifications before refreshing element cache.
        unsafe {
            let _ = SendMessageTimeoutW(
                hwnd,
                WM_NULL,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                50,
                None,
            );
        }
    }
}

fn refresh_element_after_action(
    ctx: &UiaWorkerCtx,
    el: &IUIAutomationElement,
) -> Result<UiElementInfo, DesktopError> {
    // SAFETY: `el` and `ctx.read_cache` live on the owning MTA UIA worker thread.
    match unsafe { el.BuildUpdatedCache(&ctx.read_cache) } {
        Ok(updated) => extract_cached_element_info(&updated),
        Err(_) => extract_cached_element_info(el),
    }
}

enum PatternActionErr {
    StaleBeforeDispatch(String),
    Other(DesktopError),
}

fn execute_with_stale_retry<F>(
    ctx: &UiaWorkerCtx,
    target: &UiTargetRef,
    op: F,
    flush_after_ok: bool,
) -> Result<UiElementInfo, DesktopError>
where
    F: Fn(&IUIAutomationElement) -> Result<(), PatternActionErr>,
{
    let first = resolve_target_element(ctx, target, true)?;
    match op(&first) {
        Ok(()) => {
            if flush_after_ok {
                flush_window_queue(target.window);
            }
            refresh_element_after_action(ctx, &first)
        }
        Err(PatternActionErr::StaleBeforeDispatch(detail)) => {
            tracing::debug!(window = %target.window, %detail, "UIA element stale before dispatch; re-resolving");
            let refreshed = resolve_target_element(ctx, target, false)?;
            op(&refreshed).map_err(|e| match e {
                PatternActionErr::StaleBeforeDispatch(d) => {
                    DesktopError::StaleElement { detail: d }
                }
                PatternActionErr::Other(err) => err,
            })?;
            if flush_after_ok {
                flush_window_queue(target.window);
            }
            refresh_element_after_action(ctx, &refreshed)
        }
        Err(PatternActionErr::Other(other)) => Err(other),
    }
}

fn invoke_element(el: &IUIAutomationElement) -> Result<(), PatternActionErr> {
    // SAFETY: Pattern lookup and `Invoke` execute on the owning MTA UIA thread.
    let pattern: IUIAutomationInvokePattern =
        unsafe { el.GetCurrentPatternAs(UIA_InvokePatternId) }.map_err(|e| {
            if e.code().0 == UIA_STALE_HRESULT {
                PatternActionErr::StaleBeforeDispatch(e.to_string())
            } else {
                PatternActionErr::Other(DesktopError::PatternUnsupported {
                    pattern: "Invoke",
                    detail: e.to_string(),
                })
            }
        })?;
    // SAFETY: `pattern` is a valid `IUIAutomationInvokePattern`.
    unsafe { pattern.Invoke() }
        .map_err(|e| PatternActionErr::Other(map_uia_err("InvokePattern::Invoke", e)))
}

fn set_element_value(el: &IUIAutomationElement, value: &str) -> Result<(), PatternActionErr> {
    // SAFETY: Pattern lookup and `SetValue` execute on the owning MTA UIA thread.
    let pattern: IUIAutomationValuePattern = unsafe { el.GetCurrentPatternAs(UIA_ValuePatternId) }
        .map_err(|e| {
            if e.code().0 == UIA_STALE_HRESULT {
                PatternActionErr::StaleBeforeDispatch(e.to_string())
            } else {
                PatternActionErr::Other(DesktopError::PatternUnsupported {
                    pattern: "Value",
                    detail: e.to_string(),
                })
            }
        })?;
    let bstr = BSTR::from(value);
    // SAFETY: `bstr` is a valid `BSTR` borrowed for the duration of `SetValue`.
    unsafe { pattern.SetValue(&bstr) }.map_err(|e| {
        let mapped = map_uia_err("ValuePattern::SetValue", e);
        match mapped {
            DesktopError::StaleElement { detail } => PatternActionErr::StaleBeforeDispatch(detail),
            other => PatternActionErr::Other(other),
        }
    })
}

fn read_element_value(ctx: &UiaWorkerCtx, target: &UiTargetRef) -> Result<String, DesktopError> {
    let el = resolve_target_element(ctx, target, true)?;
    // SAFETY: Pattern lookup executes on the owning MTA UIA thread.
    let pattern: IUIAutomationValuePattern = unsafe { el.GetCurrentPatternAs(UIA_ValuePatternId) }
        .map_err(|e| {
            if e.code().0 == UIA_STALE_HRESULT {
                DesktopError::StaleElement {
                    detail: e.to_string(),
                }
            } else {
                DesktopError::PatternUnsupported {
                    pattern: "Value",
                    detail: e.to_string(),
                }
            }
        })?;
    // SAFETY: `pattern` is a valid `IUIAutomationValuePattern`.
    let value = unsafe { pattern.CurrentValue() }
        .map_err(|e| map_uia_err("ValuePattern::CurrentValue", e))?;
    Ok(bstr_to_string(&value))
}

fn select_element(el: &IUIAutomationElement) -> Result<(), PatternActionErr> {
    // SAFETY: Pattern lookup and `Select` execute on the owning MTA UIA thread.
    let pattern: IUIAutomationSelectionItemPattern =
        unsafe { el.GetCurrentPatternAs(UIA_SelectionItemPatternId) }.map_err(|e| {
            if e.code().0 == UIA_STALE_HRESULT {
                PatternActionErr::StaleBeforeDispatch(e.to_string())
            } else {
                PatternActionErr::Other(DesktopError::PatternUnsupported {
                    pattern: "SelectionItem",
                    detail: e.to_string(),
                })
            }
        })?;
    // SAFETY: `pattern` is a valid `IUIAutomationSelectionItemPattern`.
    unsafe { pattern.Select() }.map_err(|e| {
        let mapped = map_uia_err("SelectionItemPattern::Select", e);
        match mapped {
            DesktopError::StaleElement { detail } => PatternActionErr::StaleBeforeDispatch(detail),
            other => PatternActionErr::Other(other),
        }
    })
}

fn read_runtime_id(el: &IUIAutomationElement) -> Vec<i32> {
    // SAFETY: `GetRuntimeId` allocates a SAFEARRAY immediately wrapped in `OwnedSafeArray`.
    match unsafe { el.GetRuntimeId() } {
        Ok(ptr) => OwnedSafeArray(ptr).to_i32_vec(),
        Err(_) => Vec::new(),
    }
}

fn read_cached_runtime_id(el: &IUIAutomationElement) -> Vec<i32> {
    // SAFETY: Reading prefetched `UIA_RuntimeIdPropertyId` variant via `OwnedVariant` (frees via `VariantClear`).
    match unsafe { el.GetCachedPropertyValue(UIA_RuntimeIdPropertyId) } {
        Ok(var) => {
            let owned = OwnedVariant(var);
            unsafe {
                let inner = &*owned.0.Anonymous.Anonymous;
                if inner.vt.0 == (VT_ARRAY.0 | VT_I4.0) {
                    safe_array_to_i32_vec(inner.Anonymous.parray)
                } else {
                    Vec::new()
                }
            }
        }
        Err(_) => read_runtime_id(el),
    }
}

fn extract_cached_tree_candidate(
    el: &IUIAutomationElement,
    depth: usize,
) -> Result<UiElementInfo, DesktopError> {
    // SAFETY: All `Cached*` getters read from the prefetched local cache block (0 COM IPC calls).
    unsafe {
        let is_offscreen = el.CachedIsOffscreen().map(|b| b.as_bool()).unwrap_or(false);
        if depth > 0 && is_offscreen {
            return Err(DesktopError::ElementUnavailable {
                detail: "offscreen node skipped".to_string(),
            });
        }
        let rect = el.CachedBoundingRectangle().unwrap_or_default();
        if depth > 0 && (rect.right <= rect.left || rect.bottom <= rect.top) {
            return Err(DesktopError::ElementUnavailable {
                detail: "zero-area node skipped".to_string(),
            });
        }

        let name = bstr_to_string(&el.CachedName().map_err(|e| map_uia_err("CachedName", e))?);
        let automation_id = el
            .CachedAutomationId()
            .map(|b| bstr_to_string(&b))
            .unwrap_or_default();
        let control_type_name = el
            .CachedLocalizedControlType()
            .map(|b| bstr_to_string(&b))
            .unwrap_or_default();

        let control_type = el.CachedControlType().unwrap_or(UIA_CONTROLTYPE_ID(0));
        if depth > 0 {
            let has_ident = !name.trim().is_empty() || !automation_id.trim().is_empty();
            let is_wrapper = control_type == UIA_WindowControlTypeId
                || control_type == UIA_PaneControlTypeId
                || control_type == UIA_GroupControlTypeId
                || control_type == UIA_CustomControlTypeId;
            if !has_ident || (is_wrapper && automation_id.is_empty()) {
                return Err(DesktopError::ElementUnavailable {
                    detail: "unnamed/wrapper node skipped before SAFEARRAY read".to_string(),
                });
            }
        }

        let class_name = el
            .CachedClassName()
            .map(|b| bstr_to_string(&b))
            .unwrap_or_default();
        let is_enabled = el.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(false);
        let has_keyboard_focus = el
            .CachedHasKeyboardFocus()
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let pid = el.CachedProcessId().unwrap_or(0) as u32;

        Ok(UiElementInfo {
            runtime_id: read_cached_runtime_id(el),
            name,
            automation_id,
            class_name,
            control_type: control_type.0,
            control_type_name,
            bounding_rect: Rect {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            },
            is_enabled,
            is_offscreen,
            has_keyboard_focus,
            pid,
        })
    }
}

fn extract_cached_element_info(el: &IUIAutomationElement) -> Result<UiElementInfo, DesktopError> {
    extract_cached_tree_candidate(el, 0)
}
