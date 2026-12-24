// The images of the window, and a frame drawn into one.
#include <string.h>
#include "damage.h"
#include "gpu.h"
#include "protocols/viewporter.h"

static struct {
  VkSwapchainKHR chain;
  // How large the images are, which can be more than the window: it shows their left top corner, and a window
  // that is pulled larger gets new ones only now and then.
  uint32_t width, height, count;
  struct {
    VkImage image;
    VkImageView view;
    VkSemaphore drawn;
    Area stale;  // what others have shown since this one was
    bool fresh;  // nothing is in it yet
  } images[IMAGES];
  Room room;  // of the last frame
  uint32_t background;
  bool busy;  // the GPU was given a frame, and nobody has asked if it is done
} frame;

void frame_finish(void) {
  if (!frame.busy) return;
  vkWaitForFences(gpu.device, 1, &gpu.done, VK_TRUE, UINT64_MAX);
  vkResetFences(gpu.device, 1, &gpu.done);
  frame.busy = false;
}

static void drop_images(void) {
  for (uint32_t i = 0; i < frame.count; i++) {
    vkDestroyImageView(gpu.device, frame.images[i].view, NULL);
    vkDestroySemaphore(gpu.device, frame.images[i].drawn, NULL);
  }
  frame.count = 0;
}

void frame_close(void) {
  frame_finish();
  drop_images();
  vkDestroySwapchainKHR(gpu.device, frame.chain, NULL);
  shapes_close();
  memset(&frame, 0, sizeof frame);
}

// How few images there can be, if they are shown one after the other.
static uint32_t least_images(void) {
  VkSurfacePresentModeEXT mode = {.sType = VK_STRUCTURE_TYPE_SURFACE_PRESENT_MODE_EXT, .presentMode = VK_PRESENT_MODE_FIFO_KHR};
  VkPhysicalDeviceSurfaceInfo2KHR about = {
      .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SURFACE_INFO_2_KHR, .pNext = &mode, .surface = gpu.surface};
  VkSurfaceCapabilities2KHR can = {.sType = VK_STRUCTURE_TYPE_SURFACE_CAPABILITIES_2_KHR};
  PFN_vkGetPhysicalDeviceSurfaceCapabilities2KHR ask =
      gpu.says_least ? (PFN_vkGetPhysicalDeviceSurfaceCapabilities2KHR)vkGetInstanceProcAddr(gpu.instance, "vkGetPhysicalDeviceSurfaceCapabilities2KHR") : NULL;
  if (ask ? failed(ask(gpu.physical, &about, &can)) : failed(vkGetPhysicalDeviceSurfaceCapabilitiesKHR(gpu.physical, gpu.surface, &can.surfaceCapabilities))) return 3;
  return can.surfaceCapabilities.minImageCount;
}

static int32_t make_images(uint32_t width, uint32_t height) {
  VkSwapchainKHR before = frame.chain;
  VkSwapchainCreateInfoKHR about = {
      .sType = VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR,
      .surface = gpu.surface,
      .minImageCount = least_images(),
      .imageFormat = COLOR,
      .imageColorSpace = VK_COLOR_SPACE_SRGB_NONLINEAR_KHR,
      .imageExtent = {width, height},
      .imageArrayLayers = 1,
      .imageUsage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT,
      .preTransform = VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR,
      .compositeAlpha = VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR,
      .presentMode = VK_PRESENT_MODE_FIFO_KHR,
      .oldSwapchain = before,
  };
  if (before) TRY(vkQueueWaitIdle(gpu.queue));
  drop_images();
  frame.chain = NULL;
  TRY(vkCreateSwapchainKHR(gpu.device, &about, NULL, &frame.chain));
  vkDestroySwapchainKHR(gpu.device, before, NULL);
  VkImage images[IMAGES];
  uint32_t count = IMAGES;
  TRY(vkGetSwapchainImagesKHR(gpu.device, frame.chain, &count, images));
  for (uint32_t i = 0; i < count; i++) {
    VkImageViewCreateInfo view = {
        .sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
        .image = images[i],
        .viewType = VK_IMAGE_VIEW_TYPE_2D,
        .format = COLOR,
        .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1},
    };
    VkSemaphoreCreateInfo semaphore = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
    frame.images[i].image = images[i];
    frame.images[i].fresh = true;
    TRY(vkCreateImageView(gpu.device, &view, NULL, &frame.images[i].view));
    TRY(vkCreateSemaphore(gpu.device, &semaphore, NULL, &frame.images[i].drawn));
    frame.count = i + 1;
  }
  frame.width = width;
  frame.height = height;
  return 0;
}

int32_t frame_open(uint32_t width, uint32_t height) { return make_images(width, height); }

// Images that a window of this size fits in.
static int32_t fit(uint32_t width, uint32_t height) {
  const uint32_t step = 256;
  uint32_t wide = (width + step - 1) / step * step, high = (height + step - 1) / step * step;
  bool wasteful = (uint64_t)frame.width * frame.height > 2ull * wide * high;
  if (width <= frame.width && height <= frame.height && !wasteful) return 0;
  if (!wasteful) {
    wide = wide > frame.width ? wide : frame.width;
    high = high > frame.height ? high : frame.height;
  }
  return make_images(wide, high);
}

static void change_layout(VkImage image, VkImageLayout from, VkImageLayout to, bool before) {
  const VkPipelineStageFlags2 draws = VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT;
  const VkAccessFlags2 touches = VK_ACCESS_2_COLOR_ATTACHMENT_READ_BIT | VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT;
  VkImageMemoryBarrier2 barrier = {
      .sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,
      .srcStageMask = draws,
      .srcAccessMask = before ? 0 : touches,
      .dstStageMask = before ? draws : VK_PIPELINE_STAGE_2_NONE,
      .dstAccessMask = before ? touches : 0,
      .oldLayout = from,
      .newLayout = to,
      .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
      .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
      .image = image,
      .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1},
  };
  VkDependencyInfo all = {.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO, .imageMemoryBarrierCount = 1, .pImageMemoryBarriers = &barrier};
  vkCmdPipelineBarrier2(gpu.record, &all);
}

static VkRect2D rect_of(Area area) {
  return (VkRect2D){{area.left, area.top}, {(uint32_t)(area.right - area.left), (uint32_t)(area.bottom - area.top)}};
}

static void draw_layer(const Layer *layer, Area area, uint32_t first, uint32_t count) {
  VkRect2D cut = rect_of(area);
  vkCmdSetScissor(gpu.record, 0, 1, &cut);
  vkCmdPushConstants(gpu.record, gpu.layout, VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT, 0, sizeof *layer, layer);
  vkCmdDraw(gpu.record, 4, count, 0, first);
}

static void record(VkBuffer shapes, uint32_t image, Area area, bool whole, uint32_t width, uint32_t height, const Draw *draws, size_t count, uint32_t background) {
  VkCommandBufferBeginInfo begin = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
  vkBeginCommandBuffer(gpu.record, &begin);
  VkImage into = frame.images[image].image;
  change_layout(into, whole ? VK_IMAGE_LAYOUT_UNDEFINED : VK_IMAGE_LAYOUT_PRESENT_SRC_KHR, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, true);
  VkRenderingAttachmentInfo color = {
      .sType = VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO,
      .imageView = frame.images[image].view,
      .imageLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
      .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR,
      .storeOp = VK_ATTACHMENT_STORE_OP_STORE,
      .clearValue.color.float32 = {(background & 255) / 255.0f, (background >> 8 & 255) / 255.0f, (background >> 16 & 255) / 255.0f, 1},
  };
  VkRenderingInfo rendering = {
      .sType = VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = rect_of(area), .layerCount = 1, .colorAttachmentCount = 1, .pColorAttachments = &color};
  if (whole) rendering.renderArea = (VkRect2D){{0, 0}, {frame.width, frame.height}};
  vkCmdBeginRendering(gpu.record, &rendering);
  vkCmdBindPipeline(gpu.record, VK_PIPELINE_BIND_POINT_GRAPHICS, gpu.pipeline);
  vkCmdBindDescriptorSets(gpu.record, VK_PIPELINE_BIND_POINT_GRAPHICS, gpu.layout, 0, 1, &gpu.set, 0, NULL);
  VkDeviceSize start = 0;
  vkCmdBindVertexBuffers(gpu.record, 0, 1, &shapes, &start);
  VkViewport view = {0, 0, (float)width, (float)height, 0, 1};
  vkCmdSetViewport(gpu.record, 0, 1, &view);
  for (size_t i = 0; i < count; i++) {
    const Draw *draw = &draws[i];
    Area cut = area_common(area_cut(draw), area);
    if (area_empty(cut) || !draw->count) continue;
    Layer layer = {
        {2.0f / width, 2.0f / height}, {draw->dx, draw->dy}, {draw->left, draw->top, draw->right, draw->bottom}, draw->radius, draw->opacity};
    draw_layer(&layer, cut, draw->first, draw->count);
  }
  vkCmdEndRendering(gpu.record);
  change_layout(into, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR, false);
  vkEndCommandBuffer(gpu.record);
}

static VkResult present(uint32_t image, Area damage) {
  VkRectLayerKHR part = {.offset = {damage.left, damage.top}, .extent = rect_of(damage).extent};
  VkPresentRegionKHR region = {1, &part};
  VkPresentRegionsKHR regions = {.sType = VK_STRUCTURE_TYPE_PRESENT_REGIONS_KHR, .swapchainCount = 1, .pRegions = &region};
  VkPresentInfoKHR about = {
      .sType = VK_STRUCTURE_TYPE_PRESENT_INFO_KHR,
      .pNext = gpu.says_damage ? &regions : NULL,
      .waitSemaphoreCount = 1,
      .pWaitSemaphores = &frame.images[image].drawn,
      .swapchainCount = 1,
      .pSwapchains = &frame.chain,
      .pImageIndices = &image,
  };
  return vkQueuePresentKHR(gpu.queue, &about);
}

static int32_t draw_frame(const Draw *draws, size_t count, uint32_t background) {
  if (gpu_opened()) return -1;
  Room room = window.told;
  uint32_t width = device_pixels(room.width, room.scale), height = device_pixels(room.height, room.scale);
  if (!width || !height) return 0;
  uint32_t shapes = 1;
  for (size_t i = 0; i < count; i++) {
    if (draws[i].first + draws[i].count > shapes) shapes = draws[i].first + draws[i].count;
  }
  frame_finish();
  VkBuffer buffer = shapes_buffer(shapes);
  if (!buffer) return sorry("no memory for the shapes");

  const Area whole = {0, 0, (int32_t)width, (int32_t)height};
  bool other = room.width != frame.room.width || room.height != frame.room.height || room.scale != frame.room.scale;
  if (fit(width, height)) return -1;
  Area damage = other || background != frame.background ? whole : area_common(damage_find(shapes_all(), draws, count), whole);
  if (area_empty(damage) && !window.behind) {
    damage_done(draws, count);
    return 0;
  }
  if (area_empty(damage)) damage = (Area){0, 0, 1, 1};

  uint32_t image;
  VkResult got = vkAcquireNextImageKHR(gpu.device, frame.chain, UINT64_MAX, gpu.acquired, NULL, &image);
  if (got == VK_ERROR_OUT_OF_DATE_KHR) {
    if (make_images(frame.width, frame.height)) return -1;
    got = vkAcquireNextImageKHR(gpu.device, frame.chain, UINT64_MAX, gpu.acquired, NULL, &image);
  }
  TRY(got);
  bool all = other || frame.images[image].fresh;
  Area area = all ? whole : area_common(area_both(damage, frame.images[image].stale), whole);
  all = all || !memcmp(&area, &whole, sizeof area);
  for (uint32_t i = 0; i < frame.count; i++) frame.images[i].stale = other ? whole : area_both(frame.images[i].stale, damage);
  frame.images[image].stale = (Area){0};
  frame.images[image].fresh = false;

  record(buffer, image, area, all, width, height, draws, count, background);
  VkPipelineStageFlags stage = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
  VkSubmitInfo submit = {
      .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO,
      .waitSemaphoreCount = 1,
      .pWaitSemaphores = &gpu.acquired,
      .pWaitDstStageMask = &stage,
      .commandBufferCount = 1,
      .pCommandBuffers = &gpu.record,
      .signalSemaphoreCount = 1,
      .pSignalSemaphores = &frame.images[image].drawn,
  };
  TRY(vkQueueSubmit(gpu.queue, 1, &submit, gpu.done));
  frame.busy = true;
  if (other) {
    wp_viewport_set_source(window.viewport, 0, 0, wl_fixed_from_int((int)width), wl_fixed_from_int((int)height));
    wp_viewport_set_destination(window.viewport, (int)room.width, (int)room.height);
  }
  frame_starts();
  frame.room = room;
  frame.background = background;
  damage_done(draws, count);
  VkResult shown = present(image, damage);
  if (shown == VK_ERROR_OUT_OF_DATE_KHR) {
    // Nothing was handed over, and what `frame_starts` asked for needs that. The next frame is a whole one.
    wl_surface_commit(window.surface);
    frame.room = (Room){0};
    return make_images(frame.width, frame.height);
  }
  TRY(shown);
  return 0;
}

int32_t rim_draw(const Draw *draws, size_t count, uint32_t background) {
  if (draw_frame(draws, count, background) == 0) return 0;
  window.lost = true;
  return -1;
}
