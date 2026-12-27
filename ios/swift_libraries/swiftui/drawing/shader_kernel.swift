// Builds a pixel kernel with the argument types of one shader.
//
// Used by the Metal pipeline for fills and effects.
// Uses Metal's visible function table and premultiplied pictures.
//
// Main parts, in order: the function signature, pixel sampling, and argument bindings.

struct ShaderKernel {
    private let kind: Shader.UsageType.Kind
    private let arguments: [Shader.Argument]

    init(_ kind: Shader.UsageType.Kind, _ arguments: [Shader.Argument]) {
        self.kind = kind
        self.arguments = arguments
    }

    var argumentCount: Int { return arguments.count }

    var parameterCount: Int { return inputTypes.count + arguments.flatMap { $0.value.metalTypes }.count }

    private var inputTypes: [String] {
        switch kind {
        case .colorEffect: return ["float2", "half4"]
        case .layerEffect: return ["float2", "SwiftUI::Layer"]
        case .shapeStyle, .distortionEffect: return ["float2"]
        }
    }

    var source: String {
        let output = kind == .distortionEffect ? "float2" : "half4"
        let types = (inputTypes + arguments.flatMap { $0.value.metalTypes }).joined(separator: ", ")
        let declarations = arguments.enumerated().flatMap { entry in
            entry.element.value.declarations(entry.offset, count: arguments.count)
        }
        let suffix = arguments.enumerated().flatMap { $0.element.value.expressions($0.offset) }
        let input: [String]
        switch kind {
        case .colorEffect: input = ["point", "source.read(pixel)"]
        case .layerEffect: input = ["point", "layer"]
        case .distortionEffect, .shapeStyle: input = ["point"]
        }
        let call = "effects[0](\((input + suffix).joined(separator: ", ")))"
        let result = kind == .distortionEffect ? "layer.sample(\(call))" : call
        let parameters = ([
            "texture2d<half> source [[texture(0)]]",
            "texture2d<half, access::write> target [[texture(1)]]",
            "visible_function_table<\(output)(\(types))> effects [[buffer(0)]]",
            "constant float4 *frame [[buffer(1)]]",
            "uint2 pixel [[thread_position_in_grid]]",
        ] + declarations).joined(separator: ",\n    ")
        return """
        #include <metal_stdlib>
        using namespace metal;

        namespace SwiftUI {
            struct Layer {
                texture2d<half> texture;
                float2 mapping[5];

                half4 sample(float2 point) const {
                    constexpr sampler linear(coord::normalized, address::clamp_to_zero, filter::linear);
                    float2 uv = point.x * mapping[0] + point.y * mapping[1] + mapping[2];
                    return texture.sample(linear, clamp(uv, mapping[3], mapping[4]));
                }
            };
        }

        kernel void bridge_effect_pixels(
            \(parameters)
        ) {
            uint2 dimensions(target.get_width(), target.get_height());
            if (any(pixel >= dimensions)) { return; }
            float2 screen = float2(dimensions);
            float scale = frame[1].z;
            float2 origin = frame[0].xy - frame[1].xy;
            float2 point = origin + (float2(pixel) + 0.5f) / scale;
            SwiftUI::Layer layer {
                source,
                { float2(scale / screen.x, 0), float2(0, scale / screen.y),
                  -origin * scale / screen, float2(-1), float2(2) }
            };
            half4 color = \(result);
            if (frame[1].w > 0 && color.a > 0) {
                uint noise = (pixel.x * 1664525u) ^ (pixel.y * 1013904223u);
                color.rgb += half((float(noise & 255u) / 255.0f - 0.5f) / 255.0f) * color.a;
            }
            target.write(color, pixel);
        }
        """
    }
}

private extension Shader.Argument.Value {
    var metalTypes: [String] {
        switch self {
        case let .floats(values): return [values.count == 1 ? "float" : "float\(values.count)"]
        case .bounds: return ["float4"]
        case .color: return ["half4"]
        case .floatArray: return ["device const float *", "int"]
        case .colorArray: return ["device const half4 *", "int"]
        case .data: return ["device const void *", "int"]
        case .image: return ["texture2d<half>"]
        }
    }

    func declarations(_ index: Int, count: Int) -> [String] {
        let label = "value\(index)"
        if case .image = self { return ["texture2d<half> \(label) [[texture(\(index + 2))]]"] }
        let pointer: String
        switch self {
        case .colorArray: pointer = "device const half4 *"
        case .data: pointer = "device const uchar *"
        case .floatArray: pointer = "device const float *"
        default: pointer = "constant float *"
        }
        var result = ["\(pointer)\(label) [[buffer(\(index + 2))]]"]
        if metalTypes.count == 2 {
            result.append("constant int &count\(index) [[buffer(\(count + index + 2))]]")
        }
        return result
    }

    func expressions(_ index: Int) -> [String] {
        let label = "value\(index)"
        if metalTypes.count == 2 { return [label, "count\(index)"] }
        let type = metalTypes[0]
        switch self {
        case .image: return [label]
        case .color: return ["half4(\(components(label, count: 4)))"]
        case .bounds: return ["float4(\(components(label, count: 4)))"]
        case let .floats(values): return ["\(type)(\(components(label, count: values.count)))"]
        default: return [label]
        }
    }

    private func components(_ label: String, count: Int) -> String {
        return (0..<count).map { "\(label)[\($0)]" }.joined(separator: ", ")
    }
}
