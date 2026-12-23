use std::ffi::c_uint;

pub const GSGPU_CS_MAX_IBS_PER_SUBMIT: u32 = 4;
pub const GSGPU_TIMEOUT_INFINITE: u64 = u64::MAX;
pub const GSGPU_QUERY_FENCE_TIMEOUT_IS_ABSOLUTE: u64 = 1 << 0;
pub const GSGPU_VA_RANGE_32_BIT: u64 = 0x1;
pub const GSGPU_VA_RANGE_HIGH: u64 = 0x2;

pub const GSGPU_BO_HANDLE_TYPE_GEM_FLINK_NAME: c_uint = 0;
pub const GSGPU_BO_HANDLE_TYPE_KMS: c_uint = 1;
pub const GSGPU_BO_HANDLE_TYPE_DMA_BUF_FD: c_uint = 2;
pub const GSGPU_GPU_VA_RANGE_GENERAL: c_uint = 0;
pub const GSGPU_SW_INFO_ADDRESS32_HI: c_uint = 0;

#[repr(C)]
#[derive(Debug)]
pub struct Bo {
    _opaque: [u8; 0],
}

#[repr(C)]
#[derive(Debug)]
pub struct BoList {
    _opaque: [u8; 0],
}

#[repr(C)]
#[derive(Debug)]
pub struct Context {
    _opaque: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BoAllocRequest {
    pub alloc_size: u64,
    pub phys_alignment: u64,
    pub preferred_heap: u32,
    pub flags: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BoMetadata {
    pub flags: u64,
    pub tiling_info: u64,
    pub size_metadata: u32,
    pub umd_metadata: [u32; 64],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BoInfo {
    pub alloc_size: u64,
    pub phys_alignment: u64,
    pub preferred_heap: u32,
    pub alloc_flags: u64,
    pub metadata: BoMetadata,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BoImportResult {
    pub buf_handle: *mut Bo,
    pub alloc_size: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GdsResourceInfo {
    pub gds_gfx_partition_size: u32,
    pub compute_partition_size: u32,
    pub gds_total_size: u32,
    pub gws_per_gfx_partition: u32,
    pub gws_per_compute_partition: u32,
    pub oa_per_gfx_partition: u32,
    pub oa_per_compute_partition: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CsFence {
    pub context: *mut Context,
    pub ip_type: u32,
    pub ip_instance: u32,
    pub ring: u32,
    pub fence: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CsIbInfo {
    pub flags: u64,
    pub ib_mc_address: u64,
    pub size: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CsFenceInfo {
    pub handle: *mut Bo,
    pub offset: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CsRequest {
    pub flags: u64,
    pub ip_type: c_uint,
    pub ip_instance: c_uint,
    pub ring: u32,
    pub resources: *mut BoList,
    pub number_of_dependencies: u32,
    pub dependencies: *mut CsFence,
    pub number_of_ibs: u32,
    pub ibs: *mut CsIbInfo,
    pub seq_no: u64,
    pub fence_info: CsFenceInfo,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BufferSizeAlignments {
    pub size_local: u64,
    pub size_remote: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HeapInfo {
    pub heap_size: u64,
    pub heap_usage: u64,
    pub max_allocation: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuInfo {
    pub asic_id: u32,
    pub chip_rev: u32,
    pub chip_external_rev: u32,
    pub family_id: u32,
    pub ids_flags: u64,
    pub max_engine_clk: u64,
    pub max_memory_clk: u64,
    pub num_shader_engines: u32,
    pub num_shader_arrays_per_engine: u32,
    pub avail_quad_shader_pipes: u32,
    pub max_quad_shader_pipes: u32,
    pub cache_entries_per_quad_pipe: u32,
    pub num_hw_gfx_contexts: u32,
    pub rb_pipes: u32,
    pub enabled_rb_pipes_mask: u32,
    pub gpu_counter_freq: u32,
    pub backend_disable: [u32; 4],
    pub mc_arb_ramcfg: u32,
    pub gb_addr_cfg: u32,
    pub gb_tile_mode: [u32; 32],
    pub gb_macro_tile_mode: [u32; 16],
    pub pa_sc_raster_cfg: [u32; 4],
    pub pa_sc_raster_cfg1: [u32; 4],
    pub cu_active_number: u32,
    pub cu_ao_mask: u32,
    pub cu_bitmap: [[u32; 4]; 4],
    pub vram_type: u32,
    pub vram_bit_width: u32,
    pub ce_ram_size: u32,
    pub vce_harvest_config: u32,
    pub pci_rev_id: u32,
}
