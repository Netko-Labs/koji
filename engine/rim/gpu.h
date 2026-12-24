// The GPU, between gpu.c, which finds it and makes what lasts, and frame.c, which draws.
#pragma once
#define VK_USE_PLATFORM_WAYLAND_KHR
#include <vulkan/vulkan.h>
#include "own.h"

#define IMAGES 8

// Memory that the processor writes and the GPU reads, in place.
typedef struct {
  VkBuffer buffer;
  VkDeviceMemory memory;
  void *at;
} Shared;

extern struct Gpu {
  VkInstance instance;
  VkSurfaceKHR surface;
  VkPhysicalDevice physical;
  VkDevice device;
  uint32_t family;
  VkQueue queue;
  bool says_damage;  // VK_KHR_incremental_present
  bool says_least;   // VK_EXT_surface_maintenance1
  VkPipelineLayout layout;
  VkPipeline pipeline;
  VkDescriptorSetLayout set_layout;
  VkDescriptorPool sets;
  VkDescriptorSet set;
  VkCommandPool commands;
  VkCommandBuffer record;
  VkFence done;
  VkSemaphore acquired;
  Shared atlas;
} gpu;

typedef struct {
  float scale[2], offset[2], cut[4], radius, opacity;
} Layer;

#define COLOR VK_FORMAT_B8G8R8A8_UNORM

// NULL, or what went wrong.
const char *failed(VkResult result);
int32_t vulkan_sorry(const char *why, const char *call);
#define TRY(call)                                       \
  do {                                                  \
    const char *why = failed(call);                     \
    if (why) return vulkan_sorry(why, #call);           \
  } while (0)

bool shared_open(Shared *it, VkDeviceSize size, VkBufferUsageFlags usage);
void shared_close(Shared *it);

// pipeline.c: the atlas, and how shapes are drawn.
int32_t pipeline_open(void);

// shapes.c: the list on the GPU, with room for at least `count`, or NULL.
VkBuffer shapes_buffer(size_t count);
const Shape *shapes_all(void);
void shapes_close(void);

// frame.c
int32_t frame_open(uint32_t width, uint32_t height);
void frame_close(void);
// Waits for the GPU if it still reads the last frame. It has seldom anything left to do by now.
void frame_finish(void);
