//! `ash` looks up every function Vulkan has by name, which costs more code than the rest of the
//! renderer's set-up. Android's loader exports them, so link the ones the renderer calls instead.
//! A function missing from these lists aborts in `unlinked` when it is first called, so
//! `tests/linked.rs` compares them with the calls.
// Each linked pointer takes the type of the field it goes into.
#![allow(clippy::missing_transmute_annotations)]

use ash::vk;

unsafe extern "system" fn unlinked() {
    std::process::abort();
}

/// An `ash` table, which holds nothing but function pointers, with the named ones linked.
macro_rules! table {
    ($table:ty { $($field:ident = $symbol:ident),* $(,)? }) => {{
        unsafe extern "system" { $(fn $symbol();)* }
        const COUNT: usize = size_of::<$table>() / size_of::<unsafe extern "system" fn()>();
        unsafe {
            #[allow(unused_mut)]
            let mut table: $table = std::mem::transmute([unlinked as unsafe extern "system" fn(); COUNT]);
            $(table.$field = std::mem::transmute($symbol as unsafe extern "system" fn());)*
            table
        }
    }};
}

pub unsafe fn instance(entry: &ash::Entry, info: &vk::InstanceCreateInfo<'_>) -> ash::prelude::VkResult<ash::Instance> {
    let mut handle = vk::Instance::null();
    unsafe { (entry.fp_v1_0().create_instance)(info, std::ptr::null(), &mut handle).result()? };
    Ok(ash::Instance::from_parts_1_3(
        handle,
        table!(ash::InstanceFnV1_0 {
            destroy_instance = vkDestroyInstance,
            enumerate_physical_devices = vkEnumeratePhysicalDevices,
            enumerate_device_extension_properties = vkEnumerateDeviceExtensionProperties,
            get_physical_device_properties = vkGetPhysicalDeviceProperties,
            get_physical_device_queue_family_properties = vkGetPhysicalDeviceQueueFamilyProperties,
            get_physical_device_memory_properties = vkGetPhysicalDeviceMemoryProperties,
            create_device = vkCreateDevice,
            // `ash` finds extension functions through this.
            get_device_proc_addr = vkGetDeviceProcAddr,
        }),
        table!(ash::InstanceFnV1_1 {}),
        table!(ash::InstanceFnV1_3 {}),
    ))
}

pub unsafe fn device(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    info: &vk::DeviceCreateInfo<'_>,
) -> ash::prelude::VkResult<ash::Device> {
    let mut handle = vk::Device::null();
    unsafe { (instance.fp_v1_0().create_device)(physical, info, std::ptr::null(), &mut handle).result()? };
    #[cfg_attr(not(feature = "perf"), allow(unused_mut))]
    let mut core = table!(ash::DeviceFnV1_0 {
        destroy_device = vkDestroyDevice,
        device_wait_idle = vkDeviceWaitIdle,
        get_device_queue = vkGetDeviceQueue,
        queue_submit = vkQueueSubmit,
        allocate_memory = vkAllocateMemory,
        free_memory = vkFreeMemory,
        map_memory = vkMapMemory,
        unmap_memory = vkUnmapMemory,
        create_buffer = vkCreateBuffer,
        destroy_buffer = vkDestroyBuffer,
        get_buffer_memory_requirements = vkGetBufferMemoryRequirements,
        bind_buffer_memory = vkBindBufferMemory,
        create_image = vkCreateImage,
        destroy_image = vkDestroyImage,
        get_image_memory_requirements = vkGetImageMemoryRequirements,
        bind_image_memory = vkBindImageMemory,
        create_image_view = vkCreateImageView,
        destroy_image_view = vkDestroyImageView,
        create_sampler = vkCreateSampler,
        destroy_sampler = vkDestroySampler,
        create_shader_module = vkCreateShaderModule,
        destroy_shader_module = vkDestroyShaderModule,
        create_render_pass = vkCreateRenderPass,
        destroy_render_pass = vkDestroyRenderPass,
        create_framebuffer = vkCreateFramebuffer,
        destroy_framebuffer = vkDestroyFramebuffer,
        create_pipeline_cache = vkCreatePipelineCache,
        destroy_pipeline_cache = vkDestroyPipelineCache,
        get_pipeline_cache_data = vkGetPipelineCacheData,
        create_graphics_pipelines = vkCreateGraphicsPipelines,
        destroy_pipeline = vkDestroyPipeline,
        create_pipeline_layout = vkCreatePipelineLayout,
        destroy_pipeline_layout = vkDestroyPipelineLayout,
        create_descriptor_set_layout = vkCreateDescriptorSetLayout,
        destroy_descriptor_set_layout = vkDestroyDescriptorSetLayout,
        create_descriptor_pool = vkCreateDescriptorPool,
        destroy_descriptor_pool = vkDestroyDescriptorPool,
        allocate_descriptor_sets = vkAllocateDescriptorSets,
        free_descriptor_sets = vkFreeDescriptorSets,
        update_descriptor_sets = vkUpdateDescriptorSets,
        create_command_pool = vkCreateCommandPool,
        destroy_command_pool = vkDestroyCommandPool,
        allocate_command_buffers = vkAllocateCommandBuffers,
        reset_command_buffer = vkResetCommandBuffer,
        begin_command_buffer = vkBeginCommandBuffer,
        end_command_buffer = vkEndCommandBuffer,
        create_semaphore = vkCreateSemaphore,
        destroy_semaphore = vkDestroySemaphore,
        create_fence = vkCreateFence,
        destroy_fence = vkDestroyFence,
        wait_for_fences = vkWaitForFences,
        reset_fences = vkResetFences,
        get_fence_status = vkGetFenceStatus,
        cmd_pipeline_barrier = vkCmdPipelineBarrier,
        cmd_copy_buffer_to_image = vkCmdCopyBufferToImage,
        cmd_clear_color_image = vkCmdClearColorImage,
        cmd_begin_render_pass = vkCmdBeginRenderPass,
        cmd_end_render_pass = vkCmdEndRenderPass,
        cmd_bind_pipeline = vkCmdBindPipeline,
        cmd_bind_descriptor_sets = vkCmdBindDescriptorSets,
        cmd_bind_vertex_buffers = vkCmdBindVertexBuffers,
        cmd_set_viewport = vkCmdSetViewport,
        cmd_set_scissor = vkCmdSetScissor,
        cmd_draw = vkCmdDraw,
    });
    #[cfg(feature = "perf")]
    {
        let timing = table!(ash::DeviceFnV1_0 {
            create_query_pool = vkCreateQueryPool,
            destroy_query_pool = vkDestroyQueryPool,
            get_query_pool_results = vkGetQueryPoolResults,
            cmd_reset_query_pool = vkCmdResetQueryPool,
            cmd_write_timestamp = vkCmdWriteTimestamp,
        });
        core.create_query_pool = timing.create_query_pool;
        core.destroy_query_pool = timing.destroy_query_pool;
        core.get_query_pool_results = timing.get_query_pool_results;
        core.cmd_reset_query_pool = timing.cmd_reset_query_pool;
        core.cmd_write_timestamp = timing.cmd_write_timestamp;
    }
    Ok(ash::Device::from_parts_1_3(
        handle,
        core,
        table!(ash::DeviceFnV1_1 {}),
        table!(ash::DeviceFnV1_2 {}),
        table!(ash::DeviceFnV1_3 {}),
    ))
}
