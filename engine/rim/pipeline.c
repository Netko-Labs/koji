// What every frame uses: one pipeline for all shapes, and one atlas.
#include "gpu.h"
#include "shaders/shape.h"

static int32_t make_atlas(void) {
  if (!shared_open(&gpu.atlas, ATLAS * ATLAS, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT)) return sorry("no memory for the letters");
  VkDescriptorSetLayoutBinding binding = {
      .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .descriptorCount = 1, .stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT};
  VkDescriptorSetLayoutCreateInfo layout = {
      .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = 1, .pBindings = &binding};
  TRY(vkCreateDescriptorSetLayout(gpu.device, &layout, NULL, &gpu.set_layout));
  VkDescriptorPoolSize size = {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1};
  VkDescriptorPoolCreateInfo pool = {
      .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = 1, .poolSizeCount = 1, .pPoolSizes = &size};
  TRY(vkCreateDescriptorPool(gpu.device, &pool, NULL, &gpu.sets));
  VkDescriptorSetAllocateInfo set = {
      .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, .descriptorPool = gpu.sets, .descriptorSetCount = 1, .pSetLayouts = &gpu.set_layout};
  TRY(vkAllocateDescriptorSets(gpu.device, &set, &gpu.set));
  VkDescriptorBufferInfo all = {gpu.atlas.buffer, 0, VK_WHOLE_SIZE};
  VkWriteDescriptorSet write = {
      .sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
      .dstSet = gpu.set,
      .descriptorCount = 1,
      .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
      .pBufferInfo = &all,
  };
  vkUpdateDescriptorSets(gpu.device, 1, &write, 0, NULL);
  return 0;
}

static int32_t make_pipeline(void) {
  VkPushConstantRange push = {VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT, 0, sizeof(Layer)};
  VkPipelineLayoutCreateInfo layout = {
      .sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
      .setLayoutCount = 1,
      .pSetLayouts = &gpu.set_layout,
      .pushConstantRangeCount = 1,
      .pPushConstantRanges = &push,
  };
  TRY(vkCreatePipelineLayout(gpu.device, &layout, NULL, &gpu.layout));
  VkShaderModuleCreateInfo code = {
      .sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = sizeof SHAPE_SPIRV, .pCode = SHAPE_SPIRV};
  VkShaderModule module;
  TRY(vkCreateShaderModule(gpu.device, &code, NULL, &module));
  VkPipelineShaderStageCreateInfo stages[] = {
      {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_VERTEX_BIT, .module = module, .pName = "vertex"},
      {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .module = module, .pName = "fragment"},
  };
  VkVertexInputBindingDescription each = {0, sizeof(Shape), VK_VERTEX_INPUT_RATE_INSTANCE};
  VkVertexInputAttributeDescription fields[] = {
      {0, 0, VK_FORMAT_R32G32B32A32_SFLOAT, offsetof(Shape, x)},
      {1, 0, VK_FORMAT_R8G8B8A8_UNORM, offsetof(Shape, fill)},
      {2, 0, VK_FORMAT_R32_UINT, offsetof(Shape, edge)},
      {3, 0, VK_FORMAT_R32G32_SFLOAT, offsetof(Shape, radius)},
      {4, 0, VK_FORMAT_R16G16_UINT, offsetof(Shape, u)},
      {5, 0, VK_FORMAT_R32_UINT, offsetof(Shape, kind)},
  };
  VkPipelineVertexInputStateCreateInfo input = {
      .sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO,
      .vertexBindingDescriptionCount = 1,
      .pVertexBindingDescriptions = &each,
      .vertexAttributeDescriptionCount = sizeof fields / sizeof *fields,
      .pVertexAttributeDescriptions = fields,
  };
  VkPipelineInputAssemblyStateCreateInfo corners = {
      .sType = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP};
  VkPipelineViewportStateCreateInfo view = {
      .sType = VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, .viewportCount = 1, .scissorCount = 1};
  VkPipelineRasterizationStateCreateInfo raster = {
      .sType = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .polygonMode = VK_POLYGON_MODE_FILL, .lineWidth = 1};
  VkPipelineMultisampleStateCreateInfo samples = {
      .sType = VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = VK_SAMPLE_COUNT_1_BIT};
  VkPipelineColorBlendAttachmentState over = {
      .blendEnable = VK_TRUE,
      .srcColorBlendFactor = VK_BLEND_FACTOR_ONE,
      .dstColorBlendFactor = VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
      .srcAlphaBlendFactor = VK_BLEND_FACTOR_ONE,
      .dstAlphaBlendFactor = VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
      .colorWriteMask = 0xf,
  };
  VkPipelineColorBlendStateCreateInfo blend = {
      .sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &over};
  VkDynamicState moves[] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR};
  VkPipelineDynamicStateCreateInfo dynamic = {
      .sType = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO, .dynamicStateCount = 2, .pDynamicStates = moves};
  VkFormat color = COLOR;
  VkPipelineRenderingCreateInfo target = {
      .sType = VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = 1, .pColorAttachmentFormats = &color};
  VkGraphicsPipelineCreateInfo pipeline = {
      .sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,
      .pNext = &target,
      .stageCount = 2,
      .pStages = stages,
      .pVertexInputState = &input,
      .pInputAssemblyState = &corners,
      .pViewportState = &view,
      .pRasterizationState = &raster,
      .pMultisampleState = &samples,
      .pColorBlendState = &blend,
      .pDynamicState = &dynamic,
      .layout = gpu.layout,
  };
  TRY(vkCreateGraphicsPipelines(gpu.device, NULL, 1, &pipeline, NULL, &gpu.pipeline));
  vkDestroyShaderModule(gpu.device, module, NULL);
  return 0;
}

int32_t pipeline_open(void) { return make_atlas() || make_pipeline() ? -1 : 0; }
