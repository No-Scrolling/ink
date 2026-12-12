//! Load just the Vulkan core commands used by the renderer. Ash's default
//! loader probes the full core API through 1.3, including commands outside
//! Ink's requested version. Extensions keep their separate ash loaders.
use super::Cleanup;
use anyhow::{Context, Result};
use ash::{Device, Entry, Instance, vk};
use std::{mem, ptr};

// A Vulkan PFN_vkFoo type names exactly the entry point returned for "vkFoo".
// Derive both the lookup string and the function signature from that type.
macro_rules! command {
    ($lookup:ident, $ty:ident) => {{
        let raw = $lookup(concat!(stringify!($ty), "\0"))?;
        unsafe { mem::transmute::<unsafe extern "system" fn(), vk::$ty>(raw) }
    }};
}

pub(super) unsafe fn create_instance(
    entry: &Entry,
    info: &vk::InstanceCreateInfo<'_>,
) -> Result<Instance> {
    let mut handle = vk::Instance::null();
    unsafe {
        (entry.fp_v1_0().create_instance)(info, ptr::null(), &mut handle).result()?;
    }
    let load = |name: &str| unsafe {
        entry
            .get_instance_proc_addr(handle, name[4..].as_ptr().cast())
            .context("missing Vulkan instance command")
    };
    let destroy_instance = command!(load, PFN_vkDestroyInstance);
    let cleanup = Cleanup(Some(|| unsafe { destroy_instance(handle, ptr::null()) }));
    let core = ash::InstanceFnV1_0 {
        destroy_instance,
        create_device: command!(load, PFN_vkCreateDevice),
        enumerate_physical_devices: command!(load, PFN_vkEnumeratePhysicalDevices),
        get_physical_device_properties: command!(load, PFN_vkGetPhysicalDeviceProperties),
        get_physical_device_queue_family_properties: command!(
            load,
            PFN_vkGetPhysicalDeviceQueueFamilyProperties
        ),
        get_physical_device_memory_properties: command!(
            load,
            PFN_vkGetPhysicalDeviceMemoryProperties
        ),
        get_device_proc_addr: command!(load, PFN_vkGetDeviceProcAddr),
        enumerate_device_extension_properties: command!(
            load,
            PFN_vkEnumerateDeviceExtensionProperties
        ),
        ..ash::InstanceFnV1_0::load(|_| ptr::null())
    };
    let v11 = ash::InstanceFnV1_1 {
        #[cfg(feature = "offscreen")]
        get_physical_device_properties2: command!(load, PFN_vkGetPhysicalDeviceProperties2),
        ..ash::InstanceFnV1_1::load(|_| ptr::null())
    };
    cleanup.disarm();
    Ok(Instance::from_parts_1_3(
        handle,
        core,
        v11,
        ash::InstanceFnV1_3::load(|_| ptr::null()),
    ))
}

pub(super) unsafe fn create_device(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    info: &vk::DeviceCreateInfo<'_>,
) -> Result<Device> {
    let mut handle = vk::Device::null();
    unsafe {
        (instance.fp_v1_0().create_device)(physical, info, ptr::null(), &mut handle).result()?;
    }
    let load = |name: &str| unsafe {
        instance
            .get_device_proc_addr(handle, name[4..].as_ptr().cast())
            .context("missing Vulkan device command")
    };
    let destroy_device = command!(load, PFN_vkDestroyDevice);
    let cleanup = Cleanup(Some(|| unsafe { destroy_device(handle, ptr::null()) }));
    let core = ash::DeviceFnV1_0 {
        destroy_device,
        get_device_queue: command!(load, PFN_vkGetDeviceQueue),
        queue_submit: command!(load, PFN_vkQueueSubmit),
        device_wait_idle: command!(load, PFN_vkDeviceWaitIdle),
        allocate_memory: command!(load, PFN_vkAllocateMemory),
        free_memory: command!(load, PFN_vkFreeMemory),
        map_memory: command!(load, PFN_vkMapMemory),
        unmap_memory: command!(load, PFN_vkUnmapMemory),
        bind_buffer_memory: command!(load, PFN_vkBindBufferMemory),
        bind_image_memory: command!(load, PFN_vkBindImageMemory),
        get_buffer_memory_requirements: command!(load, PFN_vkGetBufferMemoryRequirements),
        get_image_memory_requirements: command!(load, PFN_vkGetImageMemoryRequirements),
        create_fence: command!(load, PFN_vkCreateFence),
        destroy_fence: command!(load, PFN_vkDestroyFence),
        reset_fences: command!(load, PFN_vkResetFences),
        get_fence_status: command!(load, PFN_vkGetFenceStatus),
        wait_for_fences: command!(load, PFN_vkWaitForFences),
        create_semaphore: command!(load, PFN_vkCreateSemaphore),
        destroy_semaphore: command!(load, PFN_vkDestroySemaphore),
        #[cfg(feature = "perf")]
        create_query_pool: command!(load, PFN_vkCreateQueryPool),
        #[cfg(feature = "perf")]
        destroy_query_pool: command!(load, PFN_vkDestroyQueryPool),
        #[cfg(feature = "perf")]
        get_query_pool_results: command!(load, PFN_vkGetQueryPoolResults),
        create_buffer: command!(load, PFN_vkCreateBuffer),
        destroy_buffer: command!(load, PFN_vkDestroyBuffer),
        create_image: command!(load, PFN_vkCreateImage),
        destroy_image: command!(load, PFN_vkDestroyImage),
        create_image_view: command!(load, PFN_vkCreateImageView),
        destroy_image_view: command!(load, PFN_vkDestroyImageView),
        create_shader_module: command!(load, PFN_vkCreateShaderModule),
        destroy_shader_module: command!(load, PFN_vkDestroyShaderModule),
        create_pipeline_cache: command!(load, PFN_vkCreatePipelineCache),
        destroy_pipeline_cache: command!(load, PFN_vkDestroyPipelineCache),
        get_pipeline_cache_data: command!(load, PFN_vkGetPipelineCacheData),
        create_graphics_pipelines: command!(load, PFN_vkCreateGraphicsPipelines),
        destroy_pipeline: command!(load, PFN_vkDestroyPipeline),
        create_pipeline_layout: command!(load, PFN_vkCreatePipelineLayout),
        destroy_pipeline_layout: command!(load, PFN_vkDestroyPipelineLayout),
        create_sampler: command!(load, PFN_vkCreateSampler),
        destroy_sampler: command!(load, PFN_vkDestroySampler),
        create_descriptor_set_layout: command!(load, PFN_vkCreateDescriptorSetLayout),
        destroy_descriptor_set_layout: command!(load, PFN_vkDestroyDescriptorSetLayout),
        create_descriptor_pool: command!(load, PFN_vkCreateDescriptorPool),
        destroy_descriptor_pool: command!(load, PFN_vkDestroyDescriptorPool),
        allocate_descriptor_sets: command!(load, PFN_vkAllocateDescriptorSets),
        free_descriptor_sets: command!(load, PFN_vkFreeDescriptorSets),
        update_descriptor_sets: command!(load, PFN_vkUpdateDescriptorSets),
        create_framebuffer: command!(load, PFN_vkCreateFramebuffer),
        destroy_framebuffer: command!(load, PFN_vkDestroyFramebuffer),
        create_render_pass: command!(load, PFN_vkCreateRenderPass),
        destroy_render_pass: command!(load, PFN_vkDestroyRenderPass),
        create_command_pool: command!(load, PFN_vkCreateCommandPool),
        destroy_command_pool: command!(load, PFN_vkDestroyCommandPool),
        allocate_command_buffers: command!(load, PFN_vkAllocateCommandBuffers),
        begin_command_buffer: command!(load, PFN_vkBeginCommandBuffer),
        end_command_buffer: command!(load, PFN_vkEndCommandBuffer),
        reset_command_buffer: command!(load, PFN_vkResetCommandBuffer),
        cmd_bind_pipeline: command!(load, PFN_vkCmdBindPipeline),
        cmd_set_viewport: command!(load, PFN_vkCmdSetViewport),
        cmd_set_scissor: command!(load, PFN_vkCmdSetScissor),
        cmd_bind_descriptor_sets: command!(load, PFN_vkCmdBindDescriptorSets),
        cmd_bind_vertex_buffers: command!(load, PFN_vkCmdBindVertexBuffers),
        cmd_draw: command!(load, PFN_vkCmdDraw),
        cmd_copy_buffer_to_image: command!(load, PFN_vkCmdCopyBufferToImage),
        cmd_clear_color_image: command!(load, PFN_vkCmdClearColorImage),
        cmd_pipeline_barrier: command!(load, PFN_vkCmdPipelineBarrier),
        #[cfg(feature = "perf")]
        cmd_reset_query_pool: command!(load, PFN_vkCmdResetQueryPool),
        #[cfg(feature = "perf")]
        cmd_write_timestamp: command!(load, PFN_vkCmdWriteTimestamp),
        cmd_begin_render_pass: command!(load, PFN_vkCmdBeginRenderPass),
        cmd_end_render_pass: command!(load, PFN_vkCmdEndRenderPass),
        #[cfg(feature = "offscreen")]
        cmd_copy_image_to_buffer: command!(load, PFN_vkCmdCopyImageToBuffer),
        // Ask ash for its typed missing-command stubs for the remaining fields.
        ..ash::DeviceFnV1_0::load(|_| ptr::null())
    };
    cleanup.disarm();
    Ok(Device::from_parts_1_3(
        handle,
        core,
        ash::DeviceFnV1_1::load(|_| ptr::null()),
        ash::DeviceFnV1_2::load(|_| ptr::null()),
        ash::DeviceFnV1_3::load(|_| ptr::null()),
    ))
}
