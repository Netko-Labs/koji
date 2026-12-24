// Finds the GPU that the compositor draws with.
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/sysmacros.h>
#include "gpu.h"

struct Gpu gpu;

const char *failed(VkResult result) {
  switch (result) {
    case VK_SUCCESS:
    case VK_SUBOPTIMAL_KHR:
      return NULL;
    case VK_ERROR_DEVICE_LOST:
      return "the GPU was lost";
    case VK_ERROR_OUT_OF_DEVICE_MEMORY:
    case VK_ERROR_OUT_OF_HOST_MEMORY:
      return "no memory is left for the GPU";
    case VK_ERROR_SURFACE_LOST_KHR:
      return "the window was lost";
    default:
      return "Vulkan refused";
  }
}

int32_t vulkan_sorry(const char *why, const char *call) {
  fprintf(stderr, "rim: %s: %s\n", why, call);
  return -1;
}

bool shared_open(Shared *it, VkDeviceSize size, VkBufferUsageFlags usage) {
  VkBufferCreateInfo about = {.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size, .usage = usage};
  if (failed(vkCreateBuffer(gpu.device, &about, NULL, &it->buffer))) return false;
  VkMemoryRequirements needs;
  vkGetBufferMemoryRequirements(gpu.device, it->buffer, &needs);
  VkPhysicalDeviceMemoryProperties has;
  vkGetPhysicalDeviceMemoryProperties(gpu.physical, &has);
  const VkMemoryPropertyFlags must = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
  uint32_t kind = UINT32_MAX;
  for (uint32_t i = 0; i < has.memoryTypeCount; i++) {
    VkMemoryPropertyFlags flags = has.memoryTypes[i].propertyFlags;
    if (!(needs.memoryTypeBits >> i & 1) || (flags & must) != must) continue;
    bool near = flags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT && has.memoryHeaps[has.memoryTypes[i].heapIndex].size > 1ull << 30;
    if (near || kind == UINT32_MAX) kind = i;
    if (near) break;
  }
  VkMemoryAllocateInfo room = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = needs.size, .memoryTypeIndex = kind};
  return kind != UINT32_MAX && !failed(vkAllocateMemory(gpu.device, &room, NULL, &it->memory)) &&
         !failed(vkBindBufferMemory(gpu.device, it->buffer, it->memory, 0)) &&
         !failed(vkMapMemory(gpu.device, it->memory, 0, VK_WHOLE_SIZE, 0, &it->at));
}

void shared_close(Shared *it) {
  vkDestroyBuffer(gpu.device, it->buffer, NULL);
  vkFreeMemory(gpu.device, it->memory, NULL);
  memset(it, 0, sizeof *it);
}

// ---- which GPU ----

// The loader reads the driver of every GPU there could be, which takes longer than all the rest. The compositor
// said which one it uses, so only that one's is asked for.
static const char *driver_of(dev_t device) {
  char path[64];
  snprintf(path, sizeof path, "/sys/dev/char/%u:%u/device/vendor", major(device), minor(device));
  FILE *file = fopen(path, "r");
  unsigned vendor = 0;
  if (file) {
    if (fscanf(file, "%x", &vendor) != 1) vendor = 0;
    fclose(file);
  }
  switch (vendor) {
    case 0x1002: return "*radeon*,*amd*";
    case 0x8086: return "*intel*";
    case 0x10de: return "*nvidia*,*nouveau*";
    default: return NULL;
  }
}

static VkResult make_instance(void) {
  // The last two say how few images a present mode gets by with, and older drivers have not got them.
  static const char *const extensions[] = {
      VK_KHR_SURFACE_EXTENSION_NAME,
      VK_KHR_WAYLAND_SURFACE_EXTENSION_NAME,
      VK_KHR_GET_SURFACE_CAPABILITIES_2_EXTENSION_NAME,
      VK_EXT_SURFACE_MAINTENANCE_1_EXTENSION_NAME,
  };
  VkApplicationInfo app = {.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO, .pEngineName = "koji", .apiVersion = VK_API_VERSION_1_3};
  VkInstanceCreateInfo about = {
      .sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
      .pApplicationInfo = &app,
      .enabledExtensionCount = 4,
      .ppEnabledExtensionNames = extensions,
  };
  VkResult result = vkCreateInstance(&about, NULL, &gpu.instance);
  gpu.says_least = result == VK_SUCCESS;
  if (result != VK_ERROR_EXTENSION_NOT_PRESENT) return result;
  about.enabledExtensionCount = 2;
  return vkCreateInstance(&about, NULL, &gpu.instance);
}

static bool is_compositors(VkPhysicalDevice device) {
  VkPhysicalDeviceDrmPropertiesEXT drm = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DRM_PROPERTIES_EXT};
  VkPhysicalDeviceProperties2 about = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &drm};
  vkGetPhysicalDeviceProperties2(device, &about);
  int64_t high = major(window.gpu), low = minor(window.gpu);
  return (drm.hasRender && drm.renderMajor == high && drm.renderMinor == low) ||
         (drm.hasPrimary && drm.primaryMajor == high && drm.primaryMinor == low);
}

static bool find_family(VkPhysicalDevice device, uint32_t *family) {
  VkPhysicalDeviceProperties about;
  vkGetPhysicalDeviceProperties(device, &about);
  if (about.apiVersion < VK_API_VERSION_1_3) return false;
  VkQueueFamilyProperties all[16];
  uint32_t count = 16;
  vkGetPhysicalDeviceQueueFamilyProperties(device, &count, all);
  for (uint32_t i = 0; i < count; i++) {
    if (!(all[i].queueFlags & VK_QUEUE_GRAPHICS_BIT)) continue;
    if (!vkGetPhysicalDeviceWaylandPresentationSupportKHR(device, i, window.display)) continue;
    *family = i;
    return true;
  }
  return false;
}

static bool find_device(void) {
  VkPhysicalDevice all[16];
  uint32_t count = 16;
  if (failed(vkEnumeratePhysicalDevices(gpu.instance, &count, all))) return false;
  for (uint32_t i = 0; i < count; i++) {
    uint32_t family;
    if (!find_family(all[i], &family)) continue;
    bool same = window.gpu && is_compositors(all[i]);
    if (gpu.physical && !same) continue;
    gpu.physical = all[i];
    gpu.family = family;
    if (same) break;
  }
  return gpu.physical;
}

static bool has_extension(const char *name) {
  uint32_t count = 0;
  vkEnumerateDeviceExtensionProperties(gpu.physical, NULL, &count, NULL);
  VkExtensionProperties *all = malloc(count * sizeof *all);
  if (!all) return false;
  vkEnumerateDeviceExtensionProperties(gpu.physical, NULL, &count, all);
  bool has = false;
  for (uint32_t i = 0; i < count && !has; i++) has = !strcmp(all[i].extensionName, name);
  free(all);
  return has;
}

static VkResult make_device(void) {
  gpu.says_damage = has_extension(VK_KHR_INCREMENTAL_PRESENT_EXTENSION_NAME);
  const char *extensions[] = {VK_KHR_SWAPCHAIN_EXTENSION_NAME, VK_KHR_INCREMENTAL_PRESENT_EXTENSION_NAME};
  float first = 1;
  VkDeviceQueueCreateInfo queue = {
      .sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueFamilyIndex = gpu.family, .queueCount = 1, .pQueuePriorities = &first};
  VkPhysicalDeviceVulkan13Features wants = {
      .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, .dynamicRendering = VK_TRUE, .synchronization2 = VK_TRUE};
  VkDeviceCreateInfo about = {
      .sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
      .pNext = &wants,
      .queueCreateInfoCount = 1,
      .pQueueCreateInfos = &queue,
      .enabledExtensionCount = gpu.says_damage ? 2 : 1,
      .ppEnabledExtensionNames = extensions,
  };
  return vkCreateDevice(gpu.physical, &about, NULL, &gpu.device);
}

static int32_t open_all(Room room) {
  if (failed(make_instance()) || !find_device()) return sorry("no GPU with Vulkan 1.3 can draw in this window");
  TRY(make_device());
  vkGetDeviceQueue(gpu.device, gpu.family, 0, &gpu.queue);
  VkWaylandSurfaceCreateInfoKHR surface = {
      .sType = VK_STRUCTURE_TYPE_WAYLAND_SURFACE_CREATE_INFO_KHR, .display = window.display, .surface = window.surface};
  TRY(vkCreateWaylandSurfaceKHR(gpu.instance, &surface, NULL, &gpu.surface));
  VkCommandPoolCreateInfo pool = {
      .sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, .flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT, .queueFamilyIndex = gpu.family};
  TRY(vkCreateCommandPool(gpu.device, &pool, NULL, &gpu.commands));
  VkCommandBufferAllocateInfo record = {
      .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = gpu.commands, .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY, .commandBufferCount = 1};
  TRY(vkAllocateCommandBuffers(gpu.device, &record, &gpu.record));
  VkFenceCreateInfo fence = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
  TRY(vkCreateFence(gpu.device, &fence, NULL, &gpu.done));
  VkSemaphoreCreateInfo semaphore = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
  TRY(vkCreateSemaphore(gpu.device, &semaphore, NULL, &gpu.acquired));
  return pipeline_open() || frame_open(device_pixels(room.width, room.scale), device_pixels(room.height, room.scale)) ? -1 : 0;
}

// ---- on the side ----

// Loading a driver is most of what it takes to start, and all of it waits for the disk or the linker. So it is
// done on a thread, while the app gets its fonts and lays out what it shows, and is waited for by the first call
// that needs a GPU.
static struct {
  pthread_t thread;
  Room room;
  int32_t failed;
  bool running, asks;
} start;

static const char *const SELECT = "VK_LOADER_DRIVERS_SELECT";

static void *begin(void *data) {
  (void)data;
  start.failed = open_all(start.room);
  return NULL;
}

int32_t gpu_open(void) {
  const char *driver = window.gpu ? driver_of(window.gpu) : NULL;
  start.room = window.room;
  start.asks = driver && !getenv(SELECT) && !getenv("VK_DRIVER_FILES") && !getenv("VK_ICD_FILENAMES");
  if (start.asks) setenv(SELECT, driver, 1);
  start.running = !pthread_create(&start.thread, NULL, begin, NULL);
  if (!start.running) begin(NULL);
  return 0;
}

int32_t gpu_opened(void) {
  if (start.running) {
    pthread_join(start.thread, NULL);
    start.running = false;
    if (start.asks) unsetenv(SELECT);
  }
  return start.failed || !gpu.device ? -1 : 0;
}

void gpu_close(void) {
  gpu_opened();
  if (gpu.device) {
    vkDeviceWaitIdle(gpu.device);
    frame_close();
    shared_close(&gpu.atlas);
    vkDestroyPipeline(gpu.device, gpu.pipeline, NULL);
    vkDestroyPipelineLayout(gpu.device, gpu.layout, NULL);
    vkDestroyDescriptorPool(gpu.device, gpu.sets, NULL);
    vkDestroyDescriptorSetLayout(gpu.device, gpu.set_layout, NULL);
    vkDestroySemaphore(gpu.device, gpu.acquired, NULL);
    vkDestroyFence(gpu.device, gpu.done, NULL);
    vkDestroyCommandPool(gpu.device, gpu.commands, NULL);
    vkDestroyDevice(gpu.device, NULL);
  }
  if (gpu.surface) vkDestroySurfaceKHR(gpu.instance, gpu.surface, NULL);
  if (gpu.instance) vkDestroyInstance(gpu.instance, NULL);
  memset(&gpu, 0, sizeof gpu);
}
