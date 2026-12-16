//! Clean-room Microsoft `xamlOM.h` (Windows SDK 10.0.26100.0) COM struct & interface definitions.
//!
//! CRASH-SAFETY RULE:
//! `OnVisualTreeChange` receives `VisualElement` / `SourceInfo` containing `[in]` BSTR pointers
//! owned and freed by `Windows.UI.Xaml.dll`. We represent them with non-owning [`RawBstr`] so Rust
//! NEVER frees or drops Explorer's BSTRs.

#![allow(non_snake_case, non_camel_case_types, dead_code)]

use core::ffi::c_void;
use windows::Win32::Foundation::RECT;
use windows_core::{BOOL, BSTR, GUID, HRESULT, IInspectable, IUnknown, PCWSTR, interface};

/// Unique Sora Aura Taskbar TAP COM CLSID (registry-free via `InitializeXamlDiagnosticsEx`).
pub const RWE_TASKBAR_TAP_CLSID: GUID = GUID::from_u128(0x9a4f3c21_7b8e_4d1a_9c6f_3e2b1a8d5f40);

/// Default per-user Named Pipe path used when `wszInitializationData` is empty.
pub const TAP_DEFAULT_PIPE_NAME: &str = r"\\.\pipe\sora-aura-tap-v1";

pub type InstanceHandle = u64;

/// Borrowed non-owning BSTR pointer (`[in]` parameter owned by `Windows.UI.Xaml.dll`).
///
/// NEVER calls `SysFreeString`. Reads the standard Win32 4-byte length prefix safely.
#[repr(transparent)]
#[derive(Clone, Copy, Debug)]
pub struct RawBstr(pub *const u16);

impl RawBstr {
    /// Decodes a Win32 BSTR (`[u32 byte_len]` prefix immediately before UTF-16 code units)
    /// without taking ownership or freeing the underlying allocation.
    ///
    /// # Safety
    /// `self.0` must either be null or point to a valid Win32 BSTR allocated by `SysAllocString*`.
    pub unsafe fn to_string_lossy(self) -> String {
        if self.0.is_null() {
            return String::new();
        }
        // SAFETY: Valid Win32 BSTR stores its byte length in the 4 bytes preceding the UTF-16 buffer.
        let byte_len = unsafe { *(self.0.cast::<u8>().sub(4).cast::<u32>()) } as usize;
        let char_len = (byte_len / 2).min(4096);
        if char_len == 0 {
            return String::new();
        }
        // SAFETY: `self.0` points to at least `char_len` readable `u16` code units.
        let slice = unsafe { core::slice::from_raw_parts(self.0, char_len) };
        String::from_utf16_lossy(slice)
    }
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisualMutationType {
    Add = 0,
    Remove = 1,
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub enum VisualElementState {
    ErrorResolved = 0,
    ErrorResourceNotFound = 1,
    ErrorInvalidResource = 2,
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceType {
    Static = 0,
    Theme = 1,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SourceInfo {
    pub file_name: RawBstr,
    pub line_number: u32,
    pub column_number: u32,
    pub char_position: u32,
    pub hash: RawBstr,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ParentChildRelation {
    pub parent: InstanceHandle,
    pub child: InstanceHandle,
    pub child_index: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct VisualElement {
    pub handle: InstanceHandle,
    pub src_info: SourceInfo,
    pub r#type: RawBstr,
    pub name: RawBstr,
    pub num_children: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PropertyChainSource {
    pub handle: InstanceHandle,
    pub target_type: RawBstr,
    pub name: RawBstr,
    pub source: i32,
    pub src_info: SourceInfo,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PropertyChainValue {
    pub index: u32,
    pub r#type: RawBstr,
    pub declaring_type: RawBstr,
    pub value_type: RawBstr,
    pub item_type: RawBstr,
    pub value: RawBstr,
    pub overridden: BOOL,
    pub metadata_bits: i64,
    pub property_name: RawBstr,
    pub property_chain_index: u32,
}

// Compile-time x64 ABI layout assertions matching MSVC Windows SDK 10.0.26100.0 `um\xamlOM.h`:
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(core::mem::size_of::<ParentChildRelation>() == 24);
    assert!(core::mem::size_of::<SourceInfo>() == 32);
    assert!(core::mem::size_of::<VisualElement>() == 64);
    assert!(core::mem::size_of::<PropertyChainSource>() == 64);
    assert!(core::mem::size_of::<PropertyChainValue>() == 80);
};

// IID_IVisualTreeServiceCallback: {AA7A8931-80E4-4FEC-8F3B-553F87B4966E}
#[interface("AA7A8931-80E4-4FEC-8F3B-553F87B4966E")]
pub unsafe trait IVisualTreeServiceCallback: IUnknown {
    pub unsafe fn OnVisualTreeChange(
        &self,
        relation: ParentChildRelation,
        element: VisualElement,
        mutation_type: VisualMutationType,
    ) -> HRESULT;
}

// IID_IVisualTreeServiceCallback2: {BAD9EB88-AE77-4397-B948-5FA2DB0A19EA}
#[interface("BAD9EB88-AE77-4397-B948-5FA2DB0A19EA")]
pub unsafe trait IVisualTreeServiceCallback2: IVisualTreeServiceCallback {
    pub unsafe fn OnElementStateChanged(
        &self,
        element: InstanceHandle,
        element_state: VisualElementState,
        context: PCWSTR,
    ) -> HRESULT;
}

// IID_IXamlDiagnostics: {18C9E2B6-3F43-4116-9F2B-FF935D7770D2}
#[interface("18C9E2B6-3F43-4116-9F2B-FF935D7770D2")]
pub unsafe trait IXamlDiagnostics: IUnknown {
    pub unsafe fn GetDispatcher(&self, pp_dispatcher: *mut *mut c_void) -> HRESULT;
    pub unsafe fn GetUiLayer(&self, pp_layer: *mut *mut c_void) -> HRESULT;
    pub unsafe fn GetApplication(&self, pp_application: *mut *mut c_void) -> HRESULT;
    pub unsafe fn GetIInspectableFromHandle(
        &self,
        instance_handle: InstanceHandle,
        pp_instance: *mut Option<IInspectable>,
    ) -> HRESULT;
    pub unsafe fn GetHandleFromIInspectable(
        &self,
        p_instance: *mut c_void,
        p_handle: *mut InstanceHandle,
    ) -> HRESULT;
    pub unsafe fn HitTest(
        &self,
        rect: RECT,
        p_count: *mut u32,
        pp_handles: *mut *mut InstanceHandle,
    ) -> HRESULT;
    pub unsafe fn RegisterInstance(
        &self,
        p_instance: *mut c_void,
        p_handle: *mut InstanceHandle,
    ) -> HRESULT;
    pub unsafe fn GetInitializationData(&self, p_init_data: *mut BSTR) -> HRESULT;
}

// IID_IVisualTreeService: {A593B11A-D17F-48BB-8F66-83910731C8A5}
#[interface("A593B11A-D17F-48BB-8F66-83910731C8A5")]
pub unsafe trait IVisualTreeService: IUnknown {
    pub unsafe fn AdviseVisualTreeChange(&self, p_callback: *mut c_void) -> HRESULT;
    pub unsafe fn UnadviseVisualTreeChange(&self, p_callback: *mut c_void) -> HRESULT;
    pub unsafe fn GetEnums(&self, p_count: *mut u32, pp_enums: *mut *mut c_void) -> HRESULT;
    pub unsafe fn CreateInstance(
        &self,
        type_name: *const u16,
        value: *const u16,
        p_instance_handle: *mut InstanceHandle,
    ) -> HRESULT;
    pub unsafe fn GetPropertyValuesChain(
        &self,
        instance_handle: InstanceHandle,
        p_source_count: *mut u32,
        pp_sources: *mut *mut PropertyChainSource,
        p_prop_count: *mut u32,
        pp_values: *mut *mut PropertyChainValue,
    ) -> HRESULT;
    pub unsafe fn SetProperty(
        &self,
        instance_handle: InstanceHandle,
        value: InstanceHandle,
        property_index: u32,
    ) -> HRESULT;
    pub unsafe fn ClearProperty(
        &self,
        instance_handle: InstanceHandle,
        property_index: u32,
    ) -> HRESULT;
    pub unsafe fn GetCollectionCount(
        &self,
        instance_handle: InstanceHandle,
        p_size: *mut u32,
    ) -> HRESULT;
    pub unsafe fn GetCollectionElements(
        &self,
        instance_handle: InstanceHandle,
        start_index: u32,
        p_count: *mut u32,
        pp_values: *mut *mut c_void,
    ) -> HRESULT;
    pub unsafe fn AddChild(
        &self,
        parent: InstanceHandle,
        child: InstanceHandle,
        index: u32,
    ) -> HRESULT;
    pub unsafe fn RemoveChild(&self, parent: InstanceHandle, index: u32) -> HRESULT;
    pub unsafe fn ClearChildren(&self, parent: InstanceHandle) -> HRESULT;
}

// IID_IVisualTreeService2: {130F5136-EC43-4F61-89C7-9801A36D2E95}
#[interface("130F5136-EC43-4F61-89C7-9801A36D2E95")]
pub unsafe trait IVisualTreeService2: IVisualTreeService {
    pub unsafe fn GetPropertyIndex(
        &self,
        object: InstanceHandle,
        property_name: PCWSTR,
        p_property_index: *mut u32,
    ) -> HRESULT;
    pub unsafe fn GetProperty(
        &self,
        object: InstanceHandle,
        property_index: u32,
        p_value: *mut InstanceHandle,
    ) -> HRESULT;
    pub unsafe fn ReplaceResource(
        &self,
        resource_dictionary: InstanceHandle,
        key: InstanceHandle,
        new_value: InstanceHandle,
    ) -> HRESULT;
    pub unsafe fn RenderTargetBitmap(
        &self,
        handle: InstanceHandle,
        options: i32,
        max_w: u32,
        max_h: u32,
        pp_bitmap: *mut *mut c_void,
    ) -> HRESULT;
}

// IID_IVisualTreeService3: {0E79C6E0-85A0-4BE8-B41A-655CF1FD19BD}
#[interface("0E79C6E0-85A0-4BE8-B41A-655CF1FD19BD")]
pub unsafe trait IVisualTreeService3: IVisualTreeService2 {
    pub unsafe fn ResolveResource(
        &self,
        resource_context: InstanceHandle,
        resource_name: PCWSTR,
        resource_type: ResourceType,
        property_index: u32,
    ) -> HRESULT;
    pub unsafe fn GetDictionaryItem(
        &self,
        dictionary_handle: InstanceHandle,
        resource_name: PCWSTR,
        resource_is_implicit_style: BOOL,
        resource_handle: *mut InstanceHandle,
    ) -> HRESULT;
    pub unsafe fn AddDictionaryItem(
        &self,
        dictionary_handle: InstanceHandle,
        resource_key: InstanceHandle,
        resource_handle: InstanceHandle,
    ) -> HRESULT;
    pub unsafe fn RemoveDictionaryItem(
        &self,
        dictionary_handle: InstanceHandle,
        resource_key: InstanceHandle,
    ) -> HRESULT;
}

/// WinRT `Windows.Foundation.Size` (`width: f32, height: f32`) used by `IUIElement::get_DesiredSize`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct WinRtSize {
    pub width: f32,
    pub height: f32,
}

/// Minimal ABI-verified prefix of WinRT `Windows.UI.Xaml.IUIElement`
/// (Windows SDK `10.0.26100.0` `winrt\windows.ui.xaml.h`, IID `676d0be9-b65c-41c6-ba40-58cf87f201c1`).
///
/// Inherits `IInspectable` (`GetIids`, `GetRuntimeClassName`, `GetTrustLevel`) directly over `IUnknown`.
/// MUST ONLY be invoked on the owning XAML STA UI thread (dispatched via our `HWND_MESSAGE` window).
#[interface("676D0BE9-B65C-41C6-BA40-58CF87F201C1")]
pub unsafe trait IUIElement: IUnknown {
    pub unsafe fn GetIids(&self, iid_count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub unsafe fn GetRuntimeClassName(&self, class_name: *mut *mut c_void) -> HRESULT;
    pub unsafe fn GetTrustLevel(&self, trust_level: *mut i32) -> HRESULT;
    pub unsafe fn get_DesiredSize(&self, value: *mut WinRtSize) -> HRESULT;
    pub unsafe fn get_AllowDrop(&self, value: *mut u8) -> HRESULT;
    pub unsafe fn put_AllowDrop(&self, value: u8) -> HRESULT;
    pub unsafe fn get_Opacity(&self, value: *mut f64) -> HRESULT;
    pub unsafe fn put_Opacity(&self, value: f64) -> HRESULT;
}

/// WinRT `BaseValueSource::BaseValueSourceLocal` (`xamlOM.h`).
pub const BASE_VALUE_SOURCE_LOCAL: i32 = 4;

/// `IDesktopWindowXamlSourceNative` (`um\windows.ui.xaml.hosting.desktopwindowxamlsource.h`,
/// Windows SDK `10.0.26100.0`, IID `3cbcf1bf-2f76-4e9c-96ab-e84b37972554`).
#[interface("3CBCF1BF-2F76-4E9C-96AB-E84B37972554")]
pub unsafe trait IDesktopWindowXamlSourceNative: IUnknown {
    pub unsafe fn AttachToWindow(&self, parent_wnd: *mut c_void) -> HRESULT;
    pub unsafe fn get_WindowHandle(&self, hwnd: *mut *mut c_void) -> HRESULT;
}

/// Minimal ABI-verified prefix of `Windows.UI.Xaml.Hosting.IDesktopWindowXamlSource`
/// (`winrt\windows.ui.xaml.hosting.h`, Windows SDK `10.0.26100.0`, IID `d585bfe1-00ff-51be-ba1d-a1329956ea0a`).
#[interface("D585BFE1-00FF-51BE-BA1D-A1329956EA0A")]
pub unsafe trait IDesktopWindowXamlSource: IUnknown {
    pub unsafe fn GetIids(&self, iid_count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub unsafe fn GetRuntimeClassName(&self, class_name: *mut *mut c_void) -> HRESULT;
    pub unsafe fn GetTrustLevel(&self, trust_level: *mut i32) -> HRESULT;
    pub unsafe fn get_Content(&self, value: *mut Option<IUIElement>) -> HRESULT;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_bstr_reads_windows_bstr_without_taking_ownership() {
        let owned = BSTR::from("Taskbar.TaskbarFrame");
        let raw = RawBstr(owned.as_ptr());
        let decoded = unsafe { raw.to_string_lossy() };
        assert_eq!(decoded, "Taskbar.TaskbarFrame");
        // `owned` is still valid and drops cleanly here without double-free!
        assert_eq!(String::from_utf16_lossy(&owned), "Taskbar.TaskbarFrame");

        let null_raw = RawBstr(core::ptr::null());
        assert_eq!(unsafe { null_raw.to_string_lossy() }, "");
    }
}
