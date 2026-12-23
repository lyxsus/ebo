// Run a shader that Ebo printed over its rows with the browser's WebGPU. The
// shader takes its input words at binding 0, writes three words for each row
// at binding 1 and has 256 invocations in a workgroup.
export async function dispatch({ shader, input, rows }) {
  const adapter = await navigator.gpu?.requestAdapter({ powerPreference: 'high-performance' })
  if (!adapter) throw Error('This browser offers no WebGPU device. Try ebo device gpu instead.')
  const device = await adapter.requestDevice()
  try {
    device.pushErrorScope('validation')
    const module = device.createShaderModule({ code: shader })
    const pipeline = device.createComputePipeline({
      layout: 'auto',
      compute: { module, entryPoint: 'ebo_rows' },
    })
    const words = new Uint32Array(input)
    const size = rows * 12
    const buffer = (bytes, usage) => device.createBuffer({ size: bytes, usage })
    const source = buffer(words.byteLength, GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST)
    const output = buffer(size, GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC)
    const read = buffer(size, GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST)
    device.queue.writeBuffer(source, 0, words)
    const group = device.createBindGroup({
      layout: pipeline.getBindGroupLayout(0),
      entries: [source, output].map((buffer, binding) => ({ binding, resource: { buffer } })),
    })
    const commands = device.createCommandEncoder()
    const pass = commands.beginComputePass()
    pass.setPipeline(pipeline)
    pass.setBindGroup(0, group)
    pass.dispatchWorkgroups(Math.ceil(rows / 256))
    pass.end()
    commands.copyBufferToBuffer(output, 0, read, 0, size)
    device.queue.submit([commands.finish()])
    const invalid = await device.popErrorScope()
    if (invalid) throw Error('WebGPU: ' + invalid.message)
    await read.mapAsync(GPUMapMode.READ)
    const answers = Array.from(new Uint32Array(read.getMappedRange()))
    const info = adapter.info
    const name = [info?.vendor, info?.architecture].filter(Boolean).join(' ')
    return { adapter: name || 'WebGPU', answers }
  } finally {
    device.destroy()
  }
}
