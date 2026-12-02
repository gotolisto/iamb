//! UI Automation, as far as the secure-field question needs it: five interfaces, eleven
//! methods, `QueryInterface` and `Release`.
//!
//! The bindings crate declares functions and constants but no COM interfaces, so the method
//! tables are declared here. A COM interface pointer points to a pointer to a table of function
//! pointers in the order of the interface definition (`UIAutomationClient.h` of the Windows
//! SDK), after the three methods of `IUnknown`. Only the methods called have a name; the slots
//! between them are counted, and the offsets are checked when the crate is compiled.
//!
//! | Interface | Slot | Method |
//! | --- | --- | --- |
//! | all five | 2 | `Release` |
//! | `IUIAutomation` | 0 | `QueryInterface` (for `IUIAutomation2`) |
//! | `IUIAutomation` | 10 | `ElementFromHandleBuildCache` |
//! | `IUIAutomation` | 12 | `GetFocusedElementBuildCache` |
//! | `IUIAutomation` | 20 | `CreateCacheRequest` |
//! | `IUIAutomation` | 23 | `CreatePropertyCondition` |
//! | `IUIAutomation2` | 61 | `put_ConnectionTimeout` |
//! | `IUIAutomation2` | 63 | `put_TransactionTimeout` |
//! | `IUIAutomationCacheRequest` | 3 | `AddProperty` |
//! | `IUIAutomationCondition` | 2 | `Release` (its only call) |
//! | `IUIAutomationElement` | 7 | `FindFirstBuildCache` |
//! | `IUIAutomationElement` | 52 | `get_CachedProcessId` |
//! | `IUIAutomationElement` | 53 | `get_CachedControlType` |
//! | `IUIAutomationElement` | 58 | `get_CachedHasKeyboardFocus` |
//! | `IUIAutomationElement` | 67 | `get_CachedIsPassword` |
//! | `IUIAutomationElement` | 68 | `get_CachedNativeWindowHandle` |
//! | `IUIAutomationElement` | 72 | `get_CachedFrameworkId` |
//!
//! The slot numbers were counted from the SDK's interface definitions as the `windows` crate
//! 0.62 generates them (`IUIAutomation_Vtbl`, `IUIAutomation2_Vtbl`,
//! `IUIAutomationCacheRequest_Vtbl`, `IUIAutomationElement_Vtbl` in `Win32/UI/Accessibility`),
//! `IUnknown`'s three first, and the new ones (`CreatePropertyCondition` 23,
//! `FindFirstBuildCache` 7, `IUIAutomation2`'s two setters 61 and 63) were checked with
//! `offset_of!` against that crate's tables; the same
//! count gives the `Current` getters this module used before (`get_CurrentProcessId` 20,
//! `get_CurrentControlType` 21, `get_CurrentIsPassword` 35) and `GetFocusedElement` 8, which
//! the Windows tests had confirmed against real controls.
//!
//! # One call into the application
//!
//! The focused element and its properties come in **one** request: a cache request that names
//! them ([`PROPERTIES`]), passed to `GetFocusedElementBuildCache`. UI Automation fetches the
//! element and the properties together, in one round trip to the application that provides
//! it, and the `Cached` getters then read them inside this process. The application reads the
//! element and its properties together, at one moment somewhere inside that call (the answer
//! is as old as the call took, which `inspect` bounds), and an application that takes long
//! over each call takes long once, not four times (the real-machine data of the late-answer work: an answer that took
//! four round trips arrived older than its freshness bound, every time).
//!
//! # Looking inside
//!
//! The one exception to one call: a browser engine hosted inside another toolkit's window (the
//! system's web view in a `WinUI` application, `WhatsApp` for Windows in the real-machine data) can
//! leave UI Automation's focus on the engine's own window, a pane that says it does not have
//! the focus, while an element of the page has it. That answer can never be believed
//! (`classify`), so the engine's window would stay unknown for good. When the focused element
//! is such a window ([`look_inside`]), the element that has the keyboard focus is looked for
//! among the descendants of the window in front (`FindFirstBuildCache` with the condition
//! "`HasKeyboardFocus` is true", the same cache request). The first match in tree order may be a
//! container that shows the focus for what is inside it (the toolkit's element hosting the
//! page), so the search goes on inside each element found until nothing deeper has the focus,
//! and the deepest is the answer; a password field on the way ends it at once. When
//! [`MAX_LOOKS_INSIDE`] searches still find something deeper, or a call fails, or the searches
//! take longer than an answer may ([`LATE_CALL_LIMIT`](super::inspect::LATE_CALL_LIMIT)), the
//! first answer stays, which is not believed. The element found is marked as found inside
//! (`Detail::inside`) and judged by the same rules as any other (a password field is `Secure`,
//! a shell is not believed, a custom element only at a second look), and it is believed only
//! from a process the window's structure accepts, as a late answer is (`secure`, step 4): the
//! window in front may hold another process's window beside the page. An engine that draws
//! into the window without any window of its own there (`WhatsApp` for Windows: process
//! `msedgewebview2` answers for the message box) is accepted for its own framework's
//! elements in an engine's window only.
//!
//! # A hung application costs a second, not twenty
//!
//! UI Automation waits for an application that does not answer: by default 2 s to connect and
//! 20 s for each call. `inspect` gives such a call up after its limit, but its thread stays
//! blocked until the call returns, and only four threads may exist: a few hung calls (an overlay
//! that stopped answering, a taskbar busy for 3 s in the real-machine data) would leave every
//! later question unanswered. So the automation object is created as `CUIAutomation8`, whose
//! `IUIAutomation2` lets the client set both waits, and both are set to
//! [`LATE_CALL_LIMIT`](super::inspect::LATE_CALL_LIMIT): an answer that took longer than that
//! is never used anyway (`inspect`, "A late answer"). Where the class or the interface is
//! missing, the object of `CUIAutomation` is used with the system's waits.
//!
//! # Privacy
//!
//! Nothing here can read what a field holds. The methods that would (`get_CurrentName`, the
//! value and text patterns, the property getters) have no name in these tables, and the cache
//! request names six properties, none of them a name, a value or text. The getters called
//! return numbers, yes or no, a window handle, and the framework's name, which is compared
//! with the names of the system's frameworks and freed at once ([`Framework`]).

use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr::{self, NonNull};
use std::time::Instant;

use windows_sys::Win32::Foundation::{HWND, SysFreeString, SysStringLen, VARIANT_TRUE};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Variant::{
    VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL,
};
use windows_sys::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, TreeScope_Descendants, UIA_ControlTypePropertyId,
    UIA_FrameworkIdPropertyId, UIA_HasKeyboardFocusPropertyId, UIA_IsPasswordPropertyId,
    UIA_NativeWindowHandlePropertyId, UIA_ProcessIdPropertyId,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetForegroundWindow};
use windows_sys::core::BSTR;
use windows_sys::core::GUID;

use super::classify::{ControlKind, Detail, Framework, Observation, control_kind, look_inside};
use super::inspect::{Inside, LATE_CALL_LIMIT, Probe, ProbeSource, Probed};
use super::os::{focused_control, real_class};

/// The class of the automation object that lets the client set its waits
/// (`CLSID_CUIAutomation8`), and the one before it (`CLSID_CUIAutomation`), tried in this order
/// (module docs, "A hung application costs a second").
static CLASSES_AUTOMATION: [GUID; 2] = [CUIAutomation8, CUIAutomation];
/// `IID_IUIAutomation`.
static IID_AUTOMATION: GUID = GUID::from_u128(0x30cbe57d_d9d0_452a_ab13_7ac5ac4825ee);
/// `IID_IUIAutomation2`.
static IID_AUTOMATION2: GUID = GUID::from_u128(0x34723aff_0c9d_49d0_9896_7ab52df8cd8a);

/// How long UI Automation may wait for an application, to connect and for each call, in
/// milliseconds: no longer than an answer may take to still be used (module docs).
#[allow(clippy::cast_possible_truncation)] // The assertion bounds it first.
const WAIT_MS: u32 = {
    let ms = LATE_CALL_LIMIT.as_millis();
    assert!(ms > 0 && ms <= u32::MAX as u128);
    ms as u32
};

/// How many searches in a row go deeper for the element with the focus (module docs, "Looking
/// inside"): the toolkit's element hosting the page, the page, its field, one more.
const MAX_LOOKS_INSIDE: usize = 4;

/// The properties the question needs, fetched with the element (`UIA_*PropertyId`).
const PROPERTIES: [i32; 6] = [
    UIA_IsPasswordPropertyId,
    UIA_ControlTypePropertyId,
    UIA_ProcessIdPropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_NativeWindowHandlePropertyId,
    UIA_FrameworkIdPropertyId,
];

/// The size of one slot of a method table.
const SLOT: usize = size_of::<usize>();

type QueryInterface =
    unsafe extern "system" fn(this: *mut c_void, iid: *const GUID, object: *mut *mut c_void) -> i32;
type Release = unsafe extern "system" fn(this: *mut c_void) -> u32;
type SetU32 = unsafe extern "system" fn(this: *mut c_void, value: u32) -> i32;
type GetI32 = unsafe extern "system" fn(this: *mut c_void, value: *mut i32) -> i32;

/// The method table of `IUIAutomation`, up to the last method called.
#[repr(C)]
struct AutomationMethods {
    /// Slot 0.
    query_interface: QueryInterface,
    /// Slot 1: `AddRef`.
    _add_ref: usize,
    /// Slot 2.
    release: Release,
    /// Slots 3 to 9: `CompareElements`, `CompareRuntimeIds`, `GetRootElement`,
    /// `ElementFromHandle`, `ElementFromPoint`, `GetFocusedElement`,
    /// `GetRootElementBuildCache`.
    _before_from_handle: [usize; 7],
    /// Slot 10, `ElementFromHandleBuildCache`: the window in front, to look inside (module
    /// docs), and in the Windows tests an element that does not have the focus
    /// (`Session::observe_window`).
    element_from_handle_build_cache: unsafe extern "system" fn(
        this: *mut c_void,
        window: *mut c_void,
        cache_request: *mut c_void,
        element: *mut *mut c_void,
    ) -> i32,
    /// Slot 11: `ElementFromPointBuildCache`.
    _before_focused: [usize; 1],
    /// Slot 12.
    get_focused_element_build_cache: unsafe extern "system" fn(
        this: *mut c_void,
        cache_request: *mut c_void,
        element: *mut *mut c_void,
    ) -> i32,
    /// Slots 13 to 19: `CreateTreeWalker`, `get_ControlViewWalker`, `get_ContentViewWalker`,
    /// `get_RawViewWalker`, `get_RawViewCondition`, `get_ControlViewCondition`,
    /// `get_ContentViewCondition`.
    _before_cache_request: [usize; 7],
    /// Slot 20.
    create_cache_request:
        unsafe extern "system" fn(this: *mut c_void, cache_request: *mut *mut c_void) -> i32,
    /// Slots 21 and 22: `CreateTrueCondition`, `CreateFalseCondition`.
    _before_property_condition: [usize; 2],
    /// Slot 23. The value is a `VARIANT` passed by value, as the SDK declares it.
    create_property_condition: unsafe extern "system" fn(
        this: *mut c_void,
        property: i32,
        value: VARIANT,
        condition: *mut *mut c_void,
    ) -> i32,
}

/// The method table of `IUIAutomation2`, up to the last method called.
#[repr(C)]
struct Automation2Methods {
    /// `QueryInterface`, `AddRef`.
    _unknown: [usize; 2],
    /// Slot 2.
    release: Release,
    /// Slots 3 to 60: the 55 methods of `IUIAutomation` (3 to 57), `get_AutoSetFocus`,
    /// `put_AutoSetFocus`, `get_ConnectionTimeout`.
    _before_connection_timeout: [usize; 58],
    /// Slot 61: `put_ConnectionTimeout`.
    set_connection_timeout: SetU32,
    /// Slot 62: `get_TransactionTimeout`.
    _get_transaction_timeout: usize,
    /// Slot 63: `put_TransactionTimeout`.
    set_transaction_timeout: SetU32,
}

/// The method table of an interface of which only `Release` is called (`IUIAutomationCondition`).
#[repr(C)]
struct UnknownMethods {
    /// `QueryInterface`, `AddRef`.
    _unknown: [usize; 2],
    /// Slot 2.
    release: Release,
}

/// The method table of `IUIAutomationCacheRequest`, up to the last method called.
#[repr(C)]
struct CacheRequestMethods {
    /// `QueryInterface`, `AddRef`.
    _unknown: [usize; 2],
    /// Slot 2.
    release: Release,
    /// Slot 3.
    add_property: unsafe extern "system" fn(this: *mut c_void, property: i32) -> i32,
}

/// The method table of `IUIAutomationElement`, up to the last method called.
#[repr(C)]
struct ElementMethods {
    /// `QueryInterface`, `AddRef`.
    _unknown: [usize; 2],
    /// Slot 2.
    release: Release,
    /// Slots 3 to 6: `SetFocus`, `GetRuntimeId`, `FindFirst`, `FindAll`.
    _before_find: [usize; 4],
    /// Slot 7.
    find_first_build_cache: unsafe extern "system" fn(
        this: *mut c_void,
        scope: i32,
        condition: *mut c_void,
        cache_request: *mut c_void,
        found: *mut *mut c_void,
    ) -> i32,
    /// Slots 8 to 51: `FindAllBuildCache`, `BuildUpdatedCache`, the four property-value
    /// getters, the four pattern getters, `GetCachedParent`, `GetCachedChildren` (8 to 19),
    /// and the 32 `Current` property getters from `get_CurrentProcessId` to
    /// `get_CurrentProviderDescription` (20 to 51).
    _before_cached: [usize; 44],
    /// Slot 52.
    get_cached_process_id: GetI32,
    /// Slot 53.
    get_cached_control_type: GetI32,
    /// Slots 54 to 57: `get_CachedLocalizedControlType`, `get_CachedName`,
    /// `get_CachedAcceleratorKey`, `get_CachedAccessKey`.
    _before_has_focus: [usize; 4],
    /// Slot 58.
    get_cached_has_keyboard_focus: GetI32,
    /// Slots 59 to 66: `get_CachedIsKeyboardFocusable`, `get_CachedIsEnabled`,
    /// `get_CachedAutomationId`, `get_CachedClassName`, `get_CachedHelpText`,
    /// `get_CachedCulture`, `get_CachedIsControlElement`, `get_CachedIsContentElement`.
    _before_is_password: [usize; 8],
    /// Slot 67.
    get_cached_is_password: GetI32,
    /// Slot 68.
    get_cached_native_window_handle:
        unsafe extern "system" fn(this: *mut c_void, window: *mut *mut c_void) -> i32,
    /// Slots 69 to 71: `get_CachedItemType`, `get_CachedIsOffscreen`, `get_CachedOrientation`.
    _before_framework: [usize; 3],
    /// Slot 72.
    get_cached_framework_id: unsafe extern "system" fn(this: *mut c_void, name: *mut BSTR) -> i32,
}

const _: () = {
    assert!(offset_of!(AutomationMethods, query_interface) == 0);
    assert!(offset_of!(AutomationMethods, release) == 2 * SLOT);
    assert!(offset_of!(AutomationMethods, element_from_handle_build_cache) == 10 * SLOT);
    assert!(offset_of!(AutomationMethods, get_focused_element_build_cache) == 12 * SLOT);
    assert!(offset_of!(AutomationMethods, create_cache_request) == 20 * SLOT);
    assert!(offset_of!(AutomationMethods, create_property_condition) == 23 * SLOT);
    assert!(offset_of!(Automation2Methods, release) == 2 * SLOT);
    assert!(offset_of!(Automation2Methods, set_connection_timeout) == 61 * SLOT);
    assert!(offset_of!(Automation2Methods, set_transaction_timeout) == 63 * SLOT);
    assert!(offset_of!(UnknownMethods, release) == 2 * SLOT);
    assert!(offset_of!(ElementMethods, find_first_build_cache) == 7 * SLOT);
    assert!(offset_of!(CacheRequestMethods, release) == 2 * SLOT);
    assert!(offset_of!(CacheRequestMethods, add_property) == 3 * SLOT);
    assert!(offset_of!(ElementMethods, release) == 2 * SLOT);
    assert!(offset_of!(ElementMethods, get_cached_process_id) == 52 * SLOT);
    assert!(offset_of!(ElementMethods, get_cached_control_type) == 53 * SLOT);
    assert!(offset_of!(ElementMethods, get_cached_has_keyboard_focus) == 58 * SLOT);
    assert!(offset_of!(ElementMethods, get_cached_is_password) == 67 * SLOT);
    assert!(offset_of!(ElementMethods, get_cached_native_window_handle) == 68 * SLOT);
    assert!(offset_of!(ElementMethods, get_cached_framework_id) == 72 * SLOT);
};

/// The method table behind an interface pointer.
///
/// # Safety
///
/// `this` must be a live pointer to an interface whose method table starts with `T`.
unsafe fn table<'a, T>(this: NonNull<c_void>) -> &'a T {
    // SAFETY: by the caller's promise. An interface pointer points to a pointer to the
    // interface's method table, which lives as long as the object.
    unsafe { &**this.as_ptr().cast::<*const T>() }
}

/// An `IUIAutomation` this thread holds a reference to.
struct Automation(NonNull<c_void>);

impl Automation {
    fn methods(&self) -> &AutomationMethods {
        // SAFETY: `self.0` is an `IUIAutomation` pointer this value holds a reference to (it
        // comes from `CoCreateInstance` asked for that interface).
        unsafe { table(self.0) }
    }

    /// A cache request for [`PROPERTIES`], of the element alone (the default scope) and with
    /// the full element (the default mode). `None` when a call fails.
    fn cache_request(&self) -> Option<CacheRequest> {
        let mut request = ptr::null_mut();
        // SAFETY: the method is called on its own object with a valid place for the result;
        // on success it is an `IUIAutomationCacheRequest` whose reference belongs to the
        // caller.
        let result =
            unsafe { (self.methods().create_cache_request)(self.0.as_ptr(), &raw mut request) };
        if result < 0 {
            return None;
        }
        let request = CacheRequest(NonNull::new(request)?);
        for property in PROPERTIES {
            // SAFETY: the method is called on its own object with a property id.
            let added = unsafe { (request.methods().add_property)(request.0.as_ptr(), property) };
            if added < 0 {
                return None;
            }
        }
        Some(request)
    }

    /// The element with the keyboard focus, with the properties of `request`: `Ok(None)` when
    /// the system names none. One call into the application (module docs).
    fn focused_element(&self, request: &CacheRequest) -> Result<Option<Element>, ()> {
        let mut element = ptr::null_mut();
        // SAFETY: the method is called on its own object with a live cache request and a
        // valid place for the result. On success the result is null or an
        // `IUIAutomationElement` whose reference now belongs to the caller.
        let result = unsafe {
            (self.methods().get_focused_element_build_cache)(
                self.0.as_ptr(),
                request.0.as_ptr(),
                &raw mut element,
            )
        };
        if result < 0 {
            return Err(());
        }
        Ok(NonNull::new(element).map(Element))
    }

    /// The element of `window`, focused or not, with the properties of `request`: `Ok(None)`
    /// when the system gives none. A stale handle is refused by the system.
    fn window_element(&self, window: HWND, request: &CacheRequest) -> Result<Option<Element>, ()> {
        let mut element = ptr::null_mut();
        // SAFETY: the method is called on its own object with a window handle (a stale one is
        // refused), a live cache request and a valid place for the result, which on success
        // is null or an `IUIAutomationElement` whose reference belongs to the caller.
        let result = unsafe {
            (self.methods().element_from_handle_build_cache)(
                self.0.as_ptr(),
                window,
                request.0.as_ptr(),
                &raw mut element,
            )
        };
        // A failed call hands out nothing: its out-pointer is not touched.
        if result < 0 {
            return Err(());
        }
        Ok(NonNull::new(element).map(Element))
    }

    /// The condition "`HasKeyboardFocus` is true", for looking inside (module docs). `None`
    /// when the call fails: then nothing is looked inside.
    fn focus_condition(&self) -> Option<Condition> {
        let value = VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: VARIANT_0_0 {
                    vt: VT_BOOL,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 {
                        boolVal: VARIANT_TRUE,
                    },
                },
            },
        };
        let mut condition = ptr::null_mut();
        // SAFETY: the method is called on its own object with a property id, a `VARIANT`
        // holding a `VARIANT_BOOL` (nothing in it to free) and a valid place for the result;
        // on success it is an `IUIAutomationCondition` whose reference belongs to the caller.
        let result = unsafe {
            (self.methods().create_property_condition)(
                self.0.as_ptr(),
                UIA_HasKeyboardFocusPropertyId,
                value,
                &raw mut condition,
            )
        };
        // A failed call hands out nothing: its out-pointer is not touched.
        if result < 0 {
            return None;
        }
        NonNull::new(condition).map(Condition)
    }

    /// Sets how long UI Automation waits for an application, to connect and for each call, to
    /// [`WAIT_MS`] (module docs). False when the object has no `IUIAutomation2` or a setter
    /// fails: then the system's waits stay.
    fn bound_waits(&self) -> bool {
        let mut second = ptr::null_mut();
        // SAFETY: `QueryInterface` is called on its own object with a valid interface
        // identifier and a valid place for the result; on success it is an `IUIAutomation2`
        // whose reference belongs to the caller, released below.
        let asked = unsafe {
            (self.methods().query_interface)(
                self.0.as_ptr(),
                &raw const IID_AUTOMATION2,
                &raw mut second,
            )
        };
        // A failed call hands out nothing to give back.
        let Some(second) = NonNull::new(second).filter(|_| asked >= 0) else {
            return false;
        };
        // SAFETY: `second` is an `IUIAutomation2` pointer whose reference this function holds;
        // its table starts with `Automation2Methods`.
        let methods: &Automation2Methods = unsafe { table(second) };
        // SAFETY: the setters are called on their own object with a number of milliseconds.
        let set = unsafe { (methods.set_connection_timeout)(second.as_ptr(), WAIT_MS) } >= 0
            // SAFETY: as above.
            && unsafe { (methods.set_transaction_timeout)(second.as_ptr(), WAIT_MS) } >= 0;
        // SAFETY: the one reference `QueryInterface` gave is given back, once.
        unsafe { (methods.release)(second.as_ptr()) };
        set
    }
}

impl Drop for Automation {
    fn drop(&mut self) {
        // SAFETY: the one reference this value holds is given back, once.
        unsafe { (self.methods().release)(self.0.as_ptr()) };
    }
}

/// An `IUIAutomationCacheRequest` this thread holds a reference to.
struct CacheRequest(NonNull<c_void>);

impl CacheRequest {
    fn methods(&self) -> &CacheRequestMethods {
        // SAFETY: `self.0` is an `IUIAutomationCacheRequest` pointer this value holds a
        // reference to (it comes from `CreateCacheRequest`).
        unsafe { table(self.0) }
    }
}

impl Drop for CacheRequest {
    fn drop(&mut self) {
        // SAFETY: the one reference this value holds is given back, once.
        unsafe { (self.methods().release)(self.0.as_ptr()) };
    }
}

/// An `IUIAutomationCondition` this thread holds a reference to.
struct Condition(NonNull<c_void>);

impl Drop for Condition {
    fn drop(&mut self) {
        // SAFETY: `self.0` is an `IUIAutomationCondition` pointer this value holds a reference
        // to (it comes from `CreatePropertyCondition`); the one reference is given back, once.
        unsafe { (table::<UnknownMethods>(self.0).release)(self.0.as_ptr()) };
    }
}

/// An `IUIAutomationElement` this thread holds a reference to.
struct Element(NonNull<c_void>);

impl Element {
    fn methods(&self) -> &ElementMethods {
        // SAFETY: `self.0` is an `IUIAutomationElement` pointer this value holds a reference
        // to (it comes from `GetFocusedElementBuildCache`, `ElementFromHandleBuildCache` or
        // `FindFirstBuildCache`).
        unsafe { table(self.0) }
    }

    /// The first of this element's descendants that matches `condition`, with the properties
    /// of `request`: `Ok(None)` when none does. One call into the application.
    fn find_first(
        &self,
        condition: &Condition,
        request: &CacheRequest,
    ) -> Result<Option<Element>, ()> {
        let mut found = ptr::null_mut();
        // SAFETY: the method is called on its own object with a valid scope, a live condition,
        // a live cache request and a valid place for the result, which on success is null or
        // an `IUIAutomationElement` whose reference belongs to the caller.
        let result = unsafe {
            (self.methods().find_first_build_cache)(
                self.0.as_ptr(),
                TreeScope_Descendants,
                condition.0.as_ptr(),
                request.0.as_ptr(),
                &raw mut found,
            )
        };
        // A failed call hands out nothing: its out-pointer is not touched.
        if result < 0 {
            return Err(());
        }
        Ok(NonNull::new(found).map(Element))
    }

    /// One cached 32-bit property. Reads the cache inside this process.
    fn cached(&self, getter: GetI32) -> Result<i32, ()> {
        let mut value = 0;
        // SAFETY: `getter` is one of this element's own cached getters (a `BOOL` or a 32-bit
        // number), called on its own object with a valid place for the value.
        let result = unsafe { getter(self.0.as_ptr(), &raw mut value) };
        if result < 0 { Err(()) } else { Ok(value) }
    }

    /// Whether the element is a window's own: its cached `NativeWindowHandle` is not 0.
    fn window_root(&self) -> Result<bool, ()> {
        self.native_window().map(|window| window != 0)
    }

    /// The cached `NativeWindowHandle`, as a number (0: none).
    fn native_window(&self) -> Result<u64, ()> {
        let mut window = ptr::null_mut();
        // SAFETY: the method is called on its own object with a valid place for a handle.
        let result = unsafe {
            (self.methods().get_cached_native_window_handle)(self.0.as_ptr(), &raw mut window)
        };
        if result < 0 {
            Err(())
        } else {
            Ok(window as usize as u64)
        }
    }

    /// The framework of its cached `FrameworkId`; the name is freed here and not kept.
    fn framework(&self) -> Framework {
        let mut name: BSTR = ptr::null();
        // SAFETY: the method is called on its own object with a valid place for a string; on
        // success the string (or null) belongs to the caller, who frees it below.
        let result =
            unsafe { (self.methods().get_cached_framework_id)(self.0.as_ptr(), &raw mut name) };
        if result < 0 || name.is_null() {
            return Framework::Other;
        }
        // SAFETY: a string the system made: its length is stored before it, and it is valid
        // until it is freed, which happens after the comparison.
        let framework = unsafe {
            let units = std::slice::from_raw_parts(name, SysStringLen(name) as usize);
            // Long names are none of the system's: not even looked at.
            if units.len() > 16 {
                Framework::Other
            } else {
                Framework::named(&String::from_utf16_lossy(units))
            }
        };
        // SAFETY: the string belongs to this function and is freed once.
        unsafe { SysFreeString(name) };
        framework
    }

    /// The facts of the cache request.
    fn observation(&self) -> Observation {
        let methods = self.methods();
        match (
            self.cached(methods.get_cached_is_password),
            self.cached(methods.get_cached_control_type),
            self.cached(methods.get_cached_process_id),
        ) {
            (Ok(password), Ok(control_type), Ok(process)) => Observation::Element {
                password: password != 0,
                control_type,
                process: process.cast_unsigned(),
                // The detail only ever makes an element believed (`classify`), so a getter
                // that fails gives the value that believes nothing more.
                detail: Detail {
                    has_focus: self
                        .cached(methods.get_cached_has_keyboard_focus)
                        .is_ok_and(|focus| focus != 0),
                    window_root: self.window_root().unwrap_or(true),
                    framework: self.framework(),
                    inside: false,
                },
            },
            _ => Observation::Failed,
        }
    }
}

impl Drop for Element {
    fn drop(&mut self) {
        // SAFETY: the one reference this value holds is given back, once.
        unsafe { (self.methods().release)(self.0.as_ptr()) };
    }
}

/// UI Automation on the thread that opened it.
pub(super) struct Session {
    /// The cache request of every question; dropped before the automation object.
    request: Option<CacheRequest>,
    /// "`HasKeyboardFocus` is true", for looking inside; `None` when it could not be made.
    /// Dropped before the automation object.
    focus: Option<Condition>,
    /// `None` only while the session is being opened or dropped.
    automation: Option<Automation>,
}

impl Session {
    /// Initialises COM on the calling thread and creates the automation object. The thread
    /// must be one this module owns: it joins the multithreaded apartment.
    pub(super) fn open() -> Option<Self> {
        // SAFETY: the reserved pointer is null; the call is balanced by the `CoUninitialize`
        // in `Drop`, which runs on this thread because the session cannot be sent to
        // another one.
        let initialised =
            unsafe { CoInitializeEx(ptr::null(), COINIT_MULTITHREADED.cast_unsigned()) };
        if initialised < 0 {
            return None;
        }
        // From here on dropping the session uninitialises COM.
        let mut session = Self {
            request: None,
            focus: None,
            automation: None,
        };
        let automation = CLASSES_AUTOMATION.iter().find_map(create)?;
        // Best effort: without it the system's waits stay (module docs).
        let _ = automation.bound_waits();
        session.request = Some(automation.cache_request()?);
        session.focus = automation.focus_condition();
        session.automation = Some(automation);
        Some(session)
    }
}

/// An automation object of `class`, asked for `IUIAutomation`; `None` when the system has no
/// such class or the call fails.
fn create(class: &GUID) -> Option<Automation> {
    let mut automation = ptr::null_mut();
    // SAFETY: the class and interface identifiers are valid for the call, there is no outer
    // object, and `automation` is a valid place for the result. The object is created inside
    // this process; nothing is started and nothing is reached over a network.
    let created = unsafe {
        CoCreateInstance(
            class,
            ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &raw const IID_AUTOMATION,
            &raw mut automation,
        )
    };
    if created < 0 {
        return None;
    }
    NonNull::new(automation).map(Automation)
}

/// `observation`, marked as found by looking inside (`Detail::inside`).
const fn found_inside(observation: Observation) -> Observation {
    match observation {
        Observation::Element {
            password,
            control_type,
            process,
            detail,
        } => Observation::Element {
            password,
            control_type,
            process,
            detail: Detail {
                inside: true,
                ..detail
            },
        },
        other => other,
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The objects go before the apartment they live in.
        self.request = None;
        self.focus = None;
        self.automation = None;
        // SAFETY: balances the successful `CoInitializeEx` of `open`, on the same thread.
        unsafe { CoUninitialize() };
    }
}

impl Session {
    /// The focused element's two facts and its process, in one call into the application,
    /// and how long that call took.
    fn probe(&self) -> Probed {
        let started = Instant::now();
        let answered = |observation, inside| Probed {
            observation,
            chosen: Instant::now(),
            took: started.elapsed(),
            inside,
        };
        let (Some(automation), Some(request)) = (&self.automation, &self.request) else {
            return answered(Observation::Failed, None);
        };
        // The one call: the element and its properties are chosen together, here.
        let element = automation.focused_element(request);
        match element {
            Ok(Some(element)) => {
                let observation = element.observation();
                let (inner, inside) =
                    self.inside(automation, request, &element, observation, started);
                answered(inner.unwrap_or(observation), inside)
            }
            Ok(None) => answered(Observation::NoElement, None),
            Err(()) => answered(Observation::Failed, None),
        }
    }

    /// What the element with the keyboard focus inside the window in front says, when the
    /// focused `element` is a browser engine's window that says it does not have the focus
    /// (module docs, "Looking inside"), and how the search went (`None`: not tried). No
    /// observation: nothing to look inside, nothing found, or not known which element; the
    /// first answer stays.
    fn inside(
        &self,
        automation: &Automation,
        request: &CacheRequest,
        element: &Element,
        observation: Observation,
        started: Instant,
    ) -> (Option<Observation>, Option<Inside>) {
        let stop = |inside| (None, Some(inside));
        let Some(window) = element
            .native_window()
            .ok()
            .filter(|&window| window != 0)
            .and_then(|window| usize::try_from(window).ok())
        else {
            // Said only for an answer that would have been looked inside in an engine's window.
            if look_inside(ControlKind::WebEngine, observation) {
                return stop(Inside::NoWindow);
            }
            return (None, None);
        };
        let window = window as HWND;
        // A browser engine's window is told by its class (`classify::control_kind`; the style
        // only matters for the system's edit controls). Either the element's own window is one,
        // or the control with the keyboard focus in the window in front is, as `secure` reads
        // it (step 3): in WhatsApp for Windows the system names the engine's window
        // `Chrome_WidgetWin_0` as focused while UI Automation's element is the window of
        // another class, and `secure` judges by the control.
        let engine = |window: HWND| control_kind(&real_class(window), 0) == ControlKind::WebEngine;
        // SAFETY: reads what the system keeps; no window is sent a message.
        let front = unsafe { GetForegroundWindow() };
        let focused_engine = !front.is_null() && focused_control(front).is_some_and(engine);
        if !look_inside(ControlKind::WebEngine, observation) {
            return (None, None);
        }
        if !(engine(window) || focused_engine) {
            return stop(Inside::NotEngine);
        }
        let Some(focus) = self.focus.as_ref() else {
            return stop(Inside::NoCondition);
        };
        // SAFETY: reads what the system keeps about the window; a stale handle gives null.
        let root = unsafe { GetAncestor(window, GA_ROOT) };
        if root.is_null() {
            return stop(Inside::NoRoot);
        }
        let out_of_time = || started.elapsed() >= LATE_CALL_LIMIT;
        if out_of_time() {
            return stop(Inside::OutOfTime(1));
        }
        let Ok(Some(mut container)) = automation.window_element(root, request) else {
            return stop(Inside::NoRoot);
        };
        let mut deepest = None;
        for search in 1..=MAX_LOOKS_INSIDE {
            // At most four searches: the count fits.
            let n = u8::try_from(search).unwrap_or(u8::MAX);
            if out_of_time() {
                return stop(Inside::OutOfTime(n));
            }
            let Ok(found) = container.find_first(focus, request) else {
                return stop(Inside::SearchFailed(n));
            };
            let Some(found) = found else {
                // Nothing deeper has the focus: the deepest found is the answer.
                return match deepest {
                    Some(seen) => (Some(found_inside(seen)), Some(Inside::Found(n - 1))),
                    None => stop(Inside::NothingFocused(n)),
                };
            };
            let seen = found.observation();
            if matches!(seen, Observation::Element { password: true, .. }) {
                return (Some(found_inside(seen)), Some(Inside::Found(n)));
            }
            deepest = Some(seen);
            container = found;
        }
        // Still something deeper: not known which element has the focus.
        stop(Inside::TooDeep)
    }
}

#[cfg(test)]
impl Session {
    /// What the cache request gives for the element of `window`, focused or not: for the
    /// Windows test that sees `HasKeyboardFocus` false (`os_tests`).
    pub(super) fn observe_window(&self, window: u64) -> Observation {
        let (Some(automation), Some(request)) = (&self.automation, &self.request) else {
            return Observation::Failed;
        };
        match automation.window_element(usize::try_from(window).unwrap_or(0) as HWND, request) {
            Ok(Some(element)) => element.observation(),
            _ => Observation::Failed,
        }
    }

    /// The focused element's cached `NativeWindowHandle`, for the Windows test that pins its
    /// slot against the real handle (`os_tests`). `None` when there is none to read.
    pub(super) fn focused_native_window(&self) -> Option<u64> {
        let (automation, request) = (self.automation.as_ref()?, self.request.as_ref()?);
        automation
            .focused_element(request)
            .ok()
            .flatten()?
            .native_window()
            .ok()
    }
}

impl Probe for Session {
    fn observe(&mut self) -> Probed {
        self.probe()
    }
}

/// Opens a [`Session`] on the inspection thread.
#[derive(Debug, Default)]
pub(super) struct Source;

impl ProbeSource for Source {
    type Probe = Session;

    fn open(&self) -> Option<Session> {
        Session::open()
    }
}
