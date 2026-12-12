#include <android/bitmap.h>
#include <android/hardware_buffer_jni.h>
#include <android/log.h>
#include <android/surface_control_jni.h>
#include <android/sync.h>
#include <inttypes.h>
#include <poll.h>
#include <string.h>
#include <unistd.h>

// Java transaction completion stats require API 35. The NDK exposes the
// presentation fence for the same transaction on Android 14.
static void completed(void *context, ASurfaceTransactionStats *stats) {
    int fd = ASurfaceTransactionStats_getPresentFenceFd(stats);
    uint64_t displayed = 0;
    if (fd >= 0) {
        struct pollfd poll_fd = { .fd = fd, .events = POLLIN };
        if (poll(&poll_fd, 1, 100) > 0) {
            struct sync_file_info *info = sync_file_info(fd);
            if (info) {
                struct sync_fence_info *fences = sync_get_fence_info(info);
                for (uint32_t i = 0; info->status == 1 && i < info->num_fences; i++) {
                    if (fences[i].timestamp_ns > displayed) displayed = fences[i].timestamp_ns;
                }
                sync_file_info_free(info);
            }
        }
        close(fd);
    }
    __android_log_print(ANDROID_LOG_INFO, "Ink",
        "LayerFence id=%" PRIdPTR " latch_ns=%" PRId64 " display_ns=%" PRIu64,
        (intptr_t)context, ASurfaceTransactionStats_getLatchTime(stats), displayed);
}

JNIEXPORT void JNICALL Java_com_vandam_ink_DisplayProbe_observe(
        JNIEnv *env, jobject self, jobject transaction, jint id, jlong timeline) {
    ASurfaceTransaction *tx = ASurfaceTransaction_fromJava(env, transaction);
    if (timeline >= 0) ASurfaceTransaction_setFrameTimeline(tx, timeline);
    ASurfaceTransaction_setOnComplete(tx, (void *)(intptr_t)id, completed);
}

JNIEXPORT jboolean JNICALL Java_com_vandam_ink_DisplayProbe_copyPixels(
        JNIEnv *env, jobject self, jobject bitmap, jobject target, jint offset) {
    AHardwareBuffer *buffer = AHardwareBuffer_fromHardwareBuffer(env, target);
    AHardwareBuffer_Desc desc;
    AHardwareBuffer_describe(buffer, &desc);
    AndroidBitmapInfo info;
    if (AndroidBitmap_getInfo(env, bitmap, &info) || info.width != desc.width || !info.height ||
        info.format != ANDROID_BITMAP_FORMAT_RGBA_8888 || desc.format != AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM)
        return JNI_FALSE;
    void *src, *dst;
    if (AndroidBitmap_lockPixels(env, bitmap, &src)) return JNI_FALSE;
    int result = AHardwareBuffer_lock(buffer, AHARDWAREBUFFER_USAGE_CPU_WRITE_OFTEN, -1, NULL, &dst);
    if (!result) {
        for (uint32_t y = 0; y < desc.height; y++) {
            uint32_t row = (y + offset) % info.height;
            memcpy((uint32_t *)dst + y * desc.stride, (uint8_t *)src + row * info.stride, info.width * 4);
        }
        result = AHardwareBuffer_unlock(buffer, NULL);
    }
    AndroidBitmap_unlockPixels(env, bitmap);
    return result == 0;
}
