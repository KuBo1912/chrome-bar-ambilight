#![allow(
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals,
    dead_code,
    clippy::upper_case_acronyms
)]

use core::ffi::c_void;
use std::ptr::null_mut;

use crate::win32::{GetProcAddress, LoadLibraryW, BOOL, HMODULE, HRESULT, HWND, POINT, RECT, UINT};

pub type ComPtr = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

// Exact IIDs verified from C:\msys64\ucrt64\include\{dxgi.h,dxgi1_2.h,d3d11.h,dcomp.h}
pub const IID_IDXGIFactory1: GUID = GUID {
    data1: 0x770aae78,
    data2: 0xf26f,
    data3: 0x4dba,
    data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
};
pub const IID_IDXGIFactory2: GUID = GUID {
    data1: 0x50c83a1c,
    data2: 0xe072,
    data3: 0x4c48,
    data4: [0x87, 0xb0, 0x36, 0x30, 0xfa, 0x36, 0xa6, 0xd0],
};
pub const IID_IDXGIOutput1: GUID = GUID {
    data1: 0x00cddea8,
    data2: 0x939b,
    data3: 0x4b83,
    data4: [0xa3, 0x40, 0xa6, 0x85, 0x22, 0x66, 0x66, 0xcc],
};
pub const IID_IDXGIDevice: GUID = GUID {
    data1: 0x54ec77fa,
    data2: 0x1377,
    data3: 0x44e6,
    data4: [0x8c, 0x32, 0x88, 0xfd, 0x5f, 0x44, 0xc8, 0x4c],
};
pub const IID_ID3D11Texture2D: GUID = GUID {
    data1: 0x6f15aaf2,
    data2: 0xd208,
    data3: 0x4e89,
    data4: [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
};
pub const IID_IDCompositionDevice: GUID = GUID {
    data1: 0xc37ea93a,
    data2: 0xe7aa,
    data3: 0x450d,
    data4: [0xb1, 0x6f, 0x97, 0x46, 0xcb, 0x04, 0x07, 0xf3],
};

// Constants
pub const DXGI_FORMAT_B8G8R8A8_UNORM: UINT = 87;
pub const DXGI_USAGE_RENDER_TARGET_OUTPUT: UINT = 0x20;
pub const DXGI_SCALING_STRETCH: UINT = 0;
pub const DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL: UINT = 3;
pub const DXGI_ALPHA_MODE_PREMULTIPLIED: UINT = 1;

pub const DXGI_ERROR_WAIT_TIMEOUT: HRESULT = 0x887A_0027u32 as i32;
pub const DXGI_ERROR_ACCESS_LOST: HRESULT = 0x887A_0026u32 as i32;

pub const D3D_DRIVER_TYPE_UNKNOWN: UINT = 0;
pub const D3D11_SDK_VERSION: UINT = 7;
pub const D3D11_CREATE_DEVICE_BGRA_SUPPORT: UINT = 0x20;
pub const D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST: UINT = 4;

pub const D3D11_USAGE_DEFAULT: UINT = 0;
pub const D3D11_USAGE_STAGING: UINT = 3;
pub const D3D11_BIND_CONSTANT_BUFFER: UINT = 0x4;
pub const D3D11_BIND_SHADER_RESOURCE: UINT = 0x8;
pub const D3D11_CPU_ACCESS_READ: UINT = 0x20000;
pub const D3D11_MAP_READ: UINT = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_SAMPLE_DESC {
    pub Count: UINT,
    pub Quality: UINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_SWAP_CHAIN_DESC1 {
    pub Width: UINT,
    pub Height: UINT,
    pub Format: UINT,
    pub Stereo: BOOL,
    pub SampleDesc: DXGI_SAMPLE_DESC,
    pub BufferUsage: UINT,
    pub BufferCount: UINT,
    pub Scaling: UINT,
    pub SwapEffect: UINT,
    pub AlphaMode: UINT,
    pub Flags: UINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_OUTDUPL_POINTER_POSITION {
    pub Position: POINT,
    pub Visible: BOOL,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_OUTDUPL_FRAME_INFO {
    pub LastPresentTime: i64,
    pub LastMouseUpdateTime: i64,
    pub AccumulatedFrames: UINT,
    pub RectsCoalesced: BOOL,
    pub ProtectedContentMaskedOut: BOOL,
    pub PointerPosition: DXGI_OUTDUPL_POINTER_POSITION,
    pub TotalMetadataBufferSize: UINT,
    pub PointerShapeBufferSize: UINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_OUTPUT_DESC {
    pub DeviceName: [u16; 32],
    pub DesktopCoordinates: RECT,
    pub AttachedToDesktop: BOOL,
    pub Rotation: UINT,
    pub Monitor: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D11_TEXTURE2D_DESC {
    pub Width: UINT,
    pub Height: UINT,
    pub MipLevels: UINT,
    pub ArraySize: UINT,
    pub Format: UINT,
    pub SampleDesc: DXGI_SAMPLE_DESC,
    pub Usage: UINT,
    pub BindFlags: UINT,
    pub CPUAccessFlags: UINT,
    pub MiscFlags: UINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D11_BUFFER_DESC {
    pub ByteWidth: UINT,
    pub Usage: UINT,
    pub BindFlags: UINT,
    pub CPUAccessFlags: UINT,
    pub MiscFlags: UINT,
    pub StructureByteStride: UINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D11_MAPPED_SUBRESOURCE {
    pub pData: *mut c_void,
    pub RowPitch: UINT,
    pub DepthPitch: UINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D11_VIEWPORT {
    pub TopLeftX: f32,
    pub TopLeftY: f32,
    pub Width: f32,
    pub Height: f32,
    pub MinDepth: f32,
    pub MaxDepth: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D11_BOX {
    pub left: UINT,
    pub top: UINT,
    pub front: UINT,
    pub right: UINT,
    pub bottom: UINT,
    pub back: UINT,
}

// Dynamic DLL function pointer types
pub type FnCreateDXGIFactory1 = unsafe extern "system" fn(*const GUID, *mut ComPtr) -> HRESULT;
pub type FnD3D11CreateDevice = unsafe extern "system" fn(
    ComPtr,      // pAdapter
    UINT,        // DriverType
    HMODULE,     // Software
    UINT,        // Flags
    *const UINT, // pFeatureLevels
    UINT,        // FeatureLevels
    UINT,        // SDKVersion
    *mut ComPtr, // ppDevice
    *mut UINT,   // pFeatureLevel
    *mut ComPtr, // ppImmediateContext
) -> HRESULT;
pub type FnDCompositionCreateDevice =
    unsafe extern "system" fn(ComPtr, *const GUID, *mut ComPtr) -> HRESULT;
pub type FnD3DCompile = unsafe extern "system" fn(
    *const c_void, // pSrcData
    usize,         // SrcDataSize
    *const u8,     // pSourceName
    *const c_void, // pDefines
    *const c_void, // pInclude
    *const u8,     // pEntrypoint
    *const u8,     // pTarget
    UINT,          // Flags1
    UINT,          // Flags2
    *mut ComPtr,   // ppCode
    *mut ComPtr,   // ppErrorMsgs
) -> HRESULT;

pub struct GpuDlls {
    pub create_dxgi_factory1: FnCreateDXGIFactory1,
    pub d3d11_create_device: FnD3D11CreateDevice,
    pub dcomp_create_device: FnDCompositionCreateDevice,
    pub d3d_compile: FnD3DCompile,
}

fn load_proc(dll: &str, name: &[u8]) -> Option<*const c_void> {
    unsafe {
        let dll_w: Vec<u16> = dll.encode_utf16().chain(std::iter::once(0)).collect();
        let hmod = LoadLibraryW(dll_w.as_ptr());
        if hmod.is_null() {
            return None;
        }
        let p = GetProcAddress(hmod, name.as_ptr());
        if p.is_null() {
            None
        } else {
            Some(p)
        }
    }
}

pub fn load_gpu_dlls() -> Option<GpuDlls> {
    unsafe {
        Some(GpuDlls {
            create_dxgi_factory1: std::mem::transmute(load_proc(
                "dxgi.dll",
                b"CreateDXGIFactory1\0",
            )?),
            d3d11_create_device: std::mem::transmute(load_proc(
                "d3d11.dll",
                b"D3D11CreateDevice\0",
            )?),
            dcomp_create_device: std::mem::transmute(load_proc(
                "dcomp.dll",
                b"DCompositionCreateDevice\0",
            )?),
            d3d_compile: std::mem::transmute(load_proc("d3dcompiler_47.dll", b"D3DCompile\0")?),
        })
    }
}

pub fn load_d3d_compile() -> Option<FnD3DCompile> {
    unsafe { Some(std::mem::transmute(load_proc("d3dcompiler_47.dll", b"D3DCompile\0")?)) }
}

// Generic COM vtable invocation helper
#[inline]
unsafe fn vtable_fn(obj: ComPtr, slot: usize) -> *const c_void {
    let vtbl = *(obj as *const *const *const c_void);
    *vtbl.add(slot)
}

#[inline]
pub unsafe fn com_release(obj: ComPtr) {
    if !obj.is_null() {
        let f: unsafe extern "system" fn(ComPtr) -> u32 = std::mem::transmute(vtable_fn(obj, 2));
        f(obj);
    }
}

#[inline]
pub unsafe fn com_query_interface(obj: ComPtr, iid: &GUID) -> Option<ComPtr> {
    if obj.is_null() {
        return None;
    }
    let f: unsafe extern "system" fn(ComPtr, *const GUID, *mut ComPtr) -> HRESULT =
        std::mem::transmute(vtable_fn(obj, 0));
    let mut out = null_mut();
    if f(obj, iid, &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

// IDXGIFactory1 / IDXGIFactory2
pub unsafe fn factory1_enum_adapters1(factory: ComPtr, idx: UINT) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(ComPtr, UINT, *mut ComPtr) -> HRESULT =
        std::mem::transmute(vtable_fn(factory, 12));
    let mut out = null_mut();
    if f(factory, idx, &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn factory2_create_swap_chain_for_composition(
    factory2: ComPtr,
    device: ComPtr,
    desc: &DXGI_SWAP_CHAIN_DESC1,
) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(
        ComPtr,
        ComPtr,
        *const DXGI_SWAP_CHAIN_DESC1,
        ComPtr,
        *mut ComPtr,
    ) -> HRESULT = std::mem::transmute(vtable_fn(factory2, 24));
    let mut out = null_mut();
    if f(factory2, device, desc, null_mut(), &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

// IDXGIAdapter1 / IDXGIOutput / IDXGIOutput1 / IDXGIOutputDuplication
pub unsafe fn adapter_enum_outputs(adapter: ComPtr, idx: UINT) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(ComPtr, UINT, *mut ComPtr) -> HRESULT =
        std::mem::transmute(vtable_fn(adapter, 7));
    let mut out = null_mut();
    if f(adapter, idx, &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn output_get_desc(output: ComPtr) -> Option<DXGI_OUTPUT_DESC> {
    let f: unsafe extern "system" fn(ComPtr, *mut DXGI_OUTPUT_DESC) -> HRESULT =
        std::mem::transmute(vtable_fn(output, 7));
    let mut desc: DXGI_OUTPUT_DESC = std::mem::zeroed();
    if f(output, &mut desc) >= 0 {
        Some(desc)
    } else {
        None
    }
}

pub unsafe fn output1_duplicate_output(output1: ComPtr, device: ComPtr) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(ComPtr, ComPtr, *mut ComPtr) -> HRESULT =
        std::mem::transmute(vtable_fn(output1, 22));
    let mut out = null_mut();
    if f(output1, device, &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn dupl_acquire_next_frame(
    dupl: ComPtr,
    timeout_ms: UINT,
    info: &mut DXGI_OUTDUPL_FRAME_INFO,
    res_out: &mut ComPtr,
) -> HRESULT {
    let f: unsafe extern "system" fn(
        ComPtr,
        UINT,
        *mut DXGI_OUTDUPL_FRAME_INFO,
        *mut ComPtr,
    ) -> HRESULT = std::mem::transmute(vtable_fn(dupl, 8));
    f(dupl, timeout_ms, info, res_out)
}

pub unsafe fn dupl_release_frame(dupl: ComPtr) -> HRESULT {
    let f: unsafe extern "system" fn(ComPtr) -> HRESULT = std::mem::transmute(vtable_fn(dupl, 14));
    f(dupl)
}

// IDXGISwapChain1
pub unsafe fn swapchain_present(sc: ComPtr, sync_interval: UINT, flags: UINT) -> HRESULT {
    let f: unsafe extern "system" fn(ComPtr, UINT, UINT) -> HRESULT =
        std::mem::transmute(vtable_fn(sc, 8));
    f(sc, sync_interval, flags)
}

pub unsafe fn swapchain_get_buffer(sc: ComPtr, index: UINT, iid: &GUID) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(ComPtr, UINT, *const GUID, *mut ComPtr) -> HRESULT =
        std::mem::transmute(vtable_fn(sc, 9));
    let mut out = null_mut();
    if f(sc, index, iid, &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn swapchain_resize_buffers(
    sc: ComPtr,
    count: UINT,
    w: UINT,
    h: UINT,
    fmt: UINT,
    flags: UINT,
) -> HRESULT {
    let f: unsafe extern "system" fn(ComPtr, UINT, UINT, UINT, UINT, UINT) -> HRESULT =
        std::mem::transmute(vtable_fn(sc, 13));
    f(sc, count, w, h, fmt, flags)
}

// ID3D11Device
pub unsafe fn device_create_buffer(dev: ComPtr, desc: &D3D11_BUFFER_DESC) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(
        ComPtr,
        *const D3D11_BUFFER_DESC,
        *const c_void,
        *mut ComPtr,
    ) -> HRESULT = std::mem::transmute(vtable_fn(dev, 3));
    let mut out = null_mut();
    if f(dev, desc, null_mut(), &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn device_create_texture2d(dev: ComPtr, desc: &D3D11_TEXTURE2D_DESC) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(
        ComPtr,
        *const D3D11_TEXTURE2D_DESC,
        *const c_void,
        *mut ComPtr,
    ) -> HRESULT = std::mem::transmute(vtable_fn(dev, 5));
    let mut out = null_mut();
    if f(dev, desc, null_mut(), &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn device_create_srv(dev: ComPtr, res: ComPtr) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(ComPtr, ComPtr, *const c_void, *mut ComPtr) -> HRESULT =
        std::mem::transmute(vtable_fn(dev, 7));
    let mut out = null_mut();
    if f(dev, res, null_mut(), &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn device_create_rtv(dev: ComPtr, res: ComPtr) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(ComPtr, ComPtr, *const c_void, *mut ComPtr) -> HRESULT =
        std::mem::transmute(vtable_fn(dev, 9));
    let mut out = null_mut();
    if f(dev, res, null_mut(), &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn device_create_vertex_shader(dev: ComPtr, bytecode: &[u8]) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(
        ComPtr,
        *const c_void,
        usize,
        ComPtr,
        *mut ComPtr,
    ) -> HRESULT = std::mem::transmute(vtable_fn(dev, 12));
    let mut out = null_mut();
    if f(dev, bytecode.as_ptr().cast(), bytecode.len(), null_mut(), &mut out) >= 0
        && !out.is_null()
    {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn device_create_pixel_shader(dev: ComPtr, bytecode: &[u8]) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(
        ComPtr,
        *const c_void,
        usize,
        ComPtr,
        *mut ComPtr,
    ) -> HRESULT = std::mem::transmute(vtable_fn(dev, 15));
    let mut out = null_mut();
    if f(dev, bytecode.as_ptr().cast(), bytecode.len(), null_mut(), &mut out) >= 0
        && !out.is_null()
    {
        Some(out)
    } else {
        None
    }
}

// ID3D11DeviceContext
pub unsafe fn ctx_ps_set_shader_resources(ctx: ComPtr, slot: UINT, srvs: &[ComPtr]) {
    let f: unsafe extern "system" fn(ComPtr, UINT, UINT, *const ComPtr) =
        std::mem::transmute(vtable_fn(ctx, 8));
    f(ctx, slot, srvs.len() as UINT, srvs.as_ptr());
}

pub unsafe fn ctx_ps_set_shader(ctx: ComPtr, ps: ComPtr) {
    let f: unsafe extern "system" fn(ComPtr, ComPtr, *const ComPtr, UINT) =
        std::mem::transmute(vtable_fn(ctx, 9));
    f(ctx, ps, null_mut(), 0);
}

pub unsafe fn ctx_vs_set_shader(ctx: ComPtr, vs: ComPtr) {
    let f: unsafe extern "system" fn(ComPtr, ComPtr, *const ComPtr, UINT) =
        std::mem::transmute(vtable_fn(ctx, 11));
    f(ctx, vs, null_mut(), 0);
}

pub unsafe fn ctx_draw(ctx: ComPtr, vertex_count: UINT, start: UINT) {
    let f: unsafe extern "system" fn(ComPtr, UINT, UINT) = std::mem::transmute(vtable_fn(ctx, 13));
    f(ctx, vertex_count, start);
}

pub unsafe fn ctx_map(
    ctx: ComPtr,
    res: ComPtr,
    sub: UINT,
    map_type: UINT,
    flags: UINT,
) -> Option<D3D11_MAPPED_SUBRESOURCE> {
    let f: unsafe extern "system" fn(
        ComPtr,
        ComPtr,
        UINT,
        UINT,
        UINT,
        *mut D3D11_MAPPED_SUBRESOURCE,
    ) -> HRESULT = std::mem::transmute(vtable_fn(ctx, 14));
    let mut mapped: D3D11_MAPPED_SUBRESOURCE = std::mem::zeroed();
    if f(ctx, res, sub, map_type, flags, &mut mapped) >= 0 {
        Some(mapped)
    } else {
        None
    }
}

pub unsafe fn ctx_unmap(ctx: ComPtr, res: ComPtr, sub: UINT) {
    let f: unsafe extern "system" fn(ComPtr, ComPtr, UINT) =
        std::mem::transmute(vtable_fn(ctx, 15));
    f(ctx, res, sub);
}

pub unsafe fn ctx_ps_set_constant_buffers(ctx: ComPtr, slot: UINT, bufs: &[ComPtr]) {
    let f: unsafe extern "system" fn(ComPtr, UINT, UINT, *const ComPtr) =
        std::mem::transmute(vtable_fn(ctx, 16));
    f(ctx, slot, bufs.len() as UINT, bufs.as_ptr());
}

pub unsafe fn ctx_ia_set_primitive_topology(ctx: ComPtr, topo: UINT) {
    let f: unsafe extern "system" fn(ComPtr, UINT) = std::mem::transmute(vtable_fn(ctx, 24));
    f(ctx, topo);
}

pub unsafe fn ctx_om_set_render_targets(ctx: ComPtr, rtvs: &[ComPtr]) {
    let f: unsafe extern "system" fn(ComPtr, UINT, *const ComPtr, ComPtr) =
        std::mem::transmute(vtable_fn(ctx, 33));
    f(ctx, rtvs.len() as UINT, rtvs.as_ptr(), null_mut());
}

pub unsafe fn ctx_rs_set_viewports(ctx: ComPtr, vp: &D3D11_VIEWPORT) {
    let f: unsafe extern "system" fn(ComPtr, UINT, *const D3D11_VIEWPORT) =
        std::mem::transmute(vtable_fn(ctx, 44));
    f(ctx, 1, vp);
}

pub unsafe fn ctx_copy_subresource_region(
    ctx: ComPtr,
    dst: ComPtr,
    dst_x: UINT,
    dst_y: UINT,
    src: ComPtr,
    src_box: &D3D11_BOX,
) {
    let f: unsafe extern "system" fn(
        ComPtr,
        ComPtr,
        UINT,
        UINT,
        UINT,
        UINT,
        ComPtr,
        UINT,
        *const D3D11_BOX,
    ) = std::mem::transmute(vtable_fn(ctx, 46));
    f(ctx, dst, 0, dst_x, dst_y, 0, src, 0, src_box);
}

pub unsafe fn ctx_copy_resource(ctx: ComPtr, dst: ComPtr, src: ComPtr) {
    let f: unsafe extern "system" fn(ComPtr, ComPtr, ComPtr) =
        std::mem::transmute(vtable_fn(ctx, 47));
    f(ctx, dst, src);
}

pub unsafe fn ctx_update_subresource(ctx: ComPtr, dst: ComPtr, src_data: *const c_void) {
    let f: unsafe extern "system" fn(
        ComPtr,
        ComPtr,
        UINT,
        *const D3D11_BOX,
        *const c_void,
        UINT,
        UINT,
    ) = std::mem::transmute(vtable_fn(ctx, 48));
    f(ctx, dst, 0, null_mut(), src_data, 0, 0);
}

pub unsafe fn ctx_clear_rtv(ctx: ComPtr, rtv: ComPtr, color: &[f32; 4]) {
    let f: unsafe extern "system" fn(ComPtr, ComPtr, *const f32) =
        std::mem::transmute(vtable_fn(ctx, 50));
    f(ctx, rtv, color.as_ptr());
}

// ID3D10Blob
pub unsafe fn blob_as_slice<'a>(blob: ComPtr) -> &'a [u8] {
    let f_ptr: unsafe extern "system" fn(ComPtr) -> *const u8 =
        std::mem::transmute(vtable_fn(blob, 3));
    let f_len: unsafe extern "system" fn(ComPtr) -> usize =
        std::mem::transmute(vtable_fn(blob, 4));
    let ptr = f_ptr(blob);
    let len = f_len(blob);
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(ptr, len)
    }
}

// IDCompositionDevice / IDCompositionTarget / IDCompositionVisual
pub unsafe fn dcomp_commit(dev: ComPtr) -> HRESULT {
    let f: unsafe extern "system" fn(ComPtr) -> HRESULT = std::mem::transmute(vtable_fn(dev, 3));
    f(dev)
}

pub unsafe fn dcomp_create_target_for_hwnd(dev: ComPtr, hwnd: HWND, topmost: BOOL) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(ComPtr, HWND, BOOL, *mut ComPtr) -> HRESULT =
        std::mem::transmute(vtable_fn(dev, 6));
    let mut out = null_mut();
    if f(dev, hwnd, topmost, &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn dcomp_create_visual(dev: ComPtr) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(ComPtr, *mut ComPtr) -> HRESULT =
        std::mem::transmute(vtable_fn(dev, 7));
    let mut out = null_mut();
    if f(dev, &mut out) >= 0 && !out.is_null() {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn dcomp_target_set_root(target: ComPtr, visual: ComPtr) -> HRESULT {
    let f: unsafe extern "system" fn(ComPtr, ComPtr) -> HRESULT =
        std::mem::transmute(vtable_fn(target, 3));
    f(target, visual)
}

pub unsafe fn dcomp_visual_set_content(visual: ComPtr, content: ComPtr) -> HRESULT {
    let f: unsafe extern "system" fn(ComPtr, ComPtr) -> HRESULT =
        std::mem::transmute(vtable_fn(visual, 15));
    f(visual, content)
}

// ID3D11Texture2D::GetDesc (slot 10)
pub unsafe fn tex2d_get_desc(tex: ComPtr) -> D3D11_TEXTURE2D_DESC {
    let f: unsafe extern "system" fn(ComPtr, *mut D3D11_TEXTURE2D_DESC) =
        std::mem::transmute(vtable_fn(tex, 10));
    let mut desc: D3D11_TEXTURE2D_DESC = std::mem::zeroed();
    f(tex, &mut desc);
    desc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d3d11_and_dxgi_struct_sizes_match_windows_x64_abi() {
        assert_eq!(std::mem::size_of::<DXGI_SWAP_CHAIN_DESC1>(), 48);
        assert_eq!(std::mem::size_of::<DXGI_OUTDUPL_FRAME_INFO>(), 48);
        assert_eq!(std::mem::size_of::<D3D11_TEXTURE2D_DESC>(), 44);
        assert_eq!(std::mem::size_of::<D3D11_VIEWPORT>(), 24);
        assert_eq!(std::mem::size_of::<D3D11_BOX>(), 24);
    }
}
