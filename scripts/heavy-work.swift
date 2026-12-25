// Keeps every CPU core and the GPU busy for a while, to record Samples of a
// Mac under heavy work (such as `crates/core/tests/fixtures/diagnosis_heavy.jsonl`).
//
// Usage: swift scripts/heavy-work.swift <wait-seconds> <work-seconds>
//
// Waits <wait-seconds>, then runs a busy loop on every core and a Metal
// compute loop on the GPU for <work-seconds>. Start it, then start
// `record_samples` at once, so the first Samples show the Mac at rest.

import Foundation
import Metal

let arguments = CommandLine.arguments
guard arguments.count == 3, let wait = Double(arguments[1]), let work = Double(arguments[2])
else {
    print("usage: swift scripts/heavy-work.swift <wait-seconds> <work-seconds>")
    exit(1)
}

// Compile the GPU kernel before waiting, so the work starts on time.
let source = """
    #include <metal_stdlib>
    using namespace metal;
    kernel void burn(device float *out [[buffer(0)]], uint id [[thread_position_in_grid]]) {
        float x = float(id) * 0.001;
        for (int i = 0; i < 2000; i++) { x = sin(x) * 1.0001 + cos(x); }
        out[id] = x;
    }
    """
guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue() else {
    print("this Mac has no Metal GPU")
    exit(1)
}
let library = try device.makeLibrary(source: source, options: nil)
let pipeline = try device.makeComputePipelineState(function: library.makeFunction(name: "burn")!)
let count = 1 << 20
let buffer = device.makeBuffer(length: count * MemoryLayout<Float>.size, options: .storageModeShared)!

Thread.sleep(forTimeInterval: wait)
let end = Date().addingTimeInterval(work)

for _ in 0..<ProcessInfo.processInfo.activeProcessorCount {
    Thread.detachNewThread {
        var x = 0.0
        while Date() < end {
            for i in 0..<100_000 { x += Double(i).squareRoot() }
        }
        if x < 0 { print(x) }
    }
}

while Date() < end {
    let commands = queue.makeCommandBuffer()!
    let encoder = commands.makeComputeCommandEncoder()!
    encoder.setComputePipelineState(pipeline)
    encoder.setBuffer(buffer, offset: 0, index: 0)
    encoder.dispatchThreads(
        MTLSize(width: count, height: 1, depth: 1),
        threadsPerThreadgroup: MTLSize(width: pipeline.maxTotalThreadsPerThreadgroup, height: 1, depth: 1))
    encoder.endEncoding()
    commands.commit()
    commands.waitUntilCompleted()
}
