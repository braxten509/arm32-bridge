//! SceneKit shader-modifier injection (`SCNShaderModifierEntryPoint*`) atop the lit mesh shaders.
//!
//! Used by `super::solid_custom` when a SceneKit material or geometry attaches `shaderModifiers`
//! snippets (`Geometry`, `Surface`, `LightingModel`, or `Fragment`). Builds a Metal shader source
//! string wrapping the snippets around the standard `solid_corner` and `solid_color` pipeline.
//!
//! Uses `super::solid_shaders` for the base lit shader text, layer/lamp fragments, and `Looks`.
//!
//! Main parts, in order: `ShaderModifiers` data struct and `shaders_for_modified`.

use super::solid_shaders::{
    shaders_for, Looks, FIRST_LAMP, LAMP_NUMBERS, LAMP_START, LAMP_STEPS, LAYER_HELPERS, LAYER_INPUTS, LAYER_STEPS,
    SHADERS,
};

/// SceneKit shader modifier snippets injected into the standard lit mesh shaders.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct ShaderModifiers {
    pub geometry: String,
    pub surface: String,
    pub lighting_model: String,
    pub fragment: String,
    /// Struct field declarations inside `struct ModifierArgs { ... };` (always ends with `float4 _scn_time;`).
    pub uniform_fields: String,
    /// Local alias lines binding each `#pragma arguments` variable from `scn_args`.
    pub uniform_aliases: String,
    /// Extra `texture2d<float> name [[texture(N)]], sampler name_smp [[sampler(N)]]` parameters.
    pub extra_texture_inputs: String,
}

impl ShaderModifiers {
    /// Returns `true` when none of the four SceneKit shader-modifier entry points have code.
    pub(crate) fn is_empty(&self) -> bool {
        self.geometry.is_empty()
            && self.surface.is_empty()
            && self.lighting_model.is_empty()
            && self.fragment.is_empty()
    }
}

/// The shaders `solid_corner` and `solid_color` with optional SceneKit shader modifiers injected.
pub(super) fn shaders_for_modified(looks: Looks, modifiers: &ShaderModifiers) -> String {
    if modifiers.is_empty() {
        return shaders_for(looks);
    }
    let mut whole = String::from(SHADERS);
    whole += &format!(
        "struct ScnFrameInfo {{ float time; float sinTime; float cosTime; float random01; }};\n\
         struct ModifierArgs {{\n{fields}\n    float4 _scn_time;\n}};\n\
         struct ScnGeometryMod {{ float4 position; float3 normal; float4 color; float2 texcoords[2]; }};\n\
         struct ScnSurfaceMod {{ float4 diffuse; float4 specular; float4 emission; float4 multiply; float4 ambient; \
         float4 transparent; float3 normal; float3 position; float2 diffuseTexcoord; float shininess; float roughness; \
         float metalness; float ambientOcclusion; }};\n\
         struct ScnLightingMod {{ float3 diffuse; float3 specular; float3 ambient; }};\n\
         struct ScnOutputMod {{ float4 color; }};\n",
        fields = modifiers.uniform_fields,
    );
    if !modifiers.geometry.is_empty() {
        let replacement = format!(
            "vertex Point solid_corner(Corner corner [[stage_in]], constant Look& look [[buffer(2)]], \
             constant ModifierArgs& scn_args [[buffer(5)]]) {{\n\
             ScnFrameInfo scn_frame = {{ scn_args._scn_time.x, scn_args._scn_time.y, scn_args._scn_time.z, scn_args._scn_time.w }};\n\
             {aliases}\n\
             ScnGeometryMod _geometry;\n\
             _geometry.position = float4(corner.place, 1.0);\n\
             _geometry.normal = corner.normal;\n\
             _geometry.color = corner.color;\n\
             _geometry.texcoords[0] = corner.spots.xy;\n\
             _geometry.texcoords[1] = corner.spots.zw;\n\
             {{\n{body}\n}}\n\
             Point made;\n\
             made.position = look.to_target * _geometry.position;\n\
             made.position.z = (made.position.z + made.position.w) * 0.5;\n\
             made.dot_size = 1.0;\n\
             made.world = (look.to_world * _geometry.position).xyz;\n\
             float3 turned = (look.turn * float4(_geometry.normal, 0.0)).xyz;\n\
             made.normal = turned / max(length(turned), 0.000001);\n\
             float2 chosen_uv = look.emission.w > 0.5 ? _geometry.texcoords[1] : _geometry.texcoords[0];\n\
             made.spot = (look.spots * float4(chosen_uv, 0.0, 1.0)).xy;\n\
             made.raw_spots = float4(_geometry.texcoords[0], _geometry.texcoords[1]);\n\
             made.color = _geometry.color;\n\
             return made;\n}}",
            aliases = modifiers.uniform_aliases,
            body = modifiers.geometry,
        );
        if let (Some(start), Some(end)) = (
            whole.find("vertex Point solid_corner("),
            whole.find("static Surface surface_of("),
        ) {
            whole.replace_range(start..end, &replacement);
        }
    }
    let (mut inputs, mut steps) = (String::new(), String::new());
    if looks.has_layers {
        whole += LAYER_HELPERS;
        inputs += LAYER_INPUTS;
        steps += LAYER_STEPS;
    }
    if looks.lamps > 0 {
        whole += LAMP_NUMBERS;
        inputs += ", constant Lamps& lamps [[buffer(4)]]";
        steps += LAMP_START;
    }
    for lamp in 0..looks.lamps {
        let place = FIRST_LAMP + lamp;
        inputs += &format!(
            ", depth2d<float> lamp{lamp} [[texture({place})]], sampler lamp{lamp}_reading [[sampler({place})]]"
        );
        steps += &LAMP_STEPS.replace("LAMP", &lamp.to_string());
    }
    inputs += ", constant ModifierArgs& scn_args [[buffer(5)]]";
    inputs += &modifiers.extra_texture_inputs;
    let holes = if looks.has_holes {
        "if (color.a <= 0.001) { discard_fragment(); }"
    } else {
        ""
    };
    let output = if looks.channel_mask {
        "return float4(look.channel_solidity.rgb * color.a, color.a);"
    } else {
        "return color;"
    };
    let surface_mod = if modifiers.surface.is_empty() {
        String::new()
    } else {
        format!(
            "{{\n{}\n}}\n\
             diffuse_rgb = _surface.diffuse.rgb;\n\
             alpha = clamp(_surface.diffuse.a, 0.0, 1.0);\n\
             surface.specular = _surface.specular.rgb;\n\
             surface.emission = _surface.emission.rgb;\n\
             surface.multiply = _surface.multiply.rgb;\n\
             surface.normal = _surface.normal / max(length(_surface.normal), 0.000001);\n\
             surface.rough = _surface.roughness;\n\
             surface.metal = _surface.metalness;\n\
             surface.around = _surface.ambientOcclusion;\n",
            modifiers.surface
        )
    };
    let lighting_mod = if modifiers.lighting_model.is_empty() {
        String::new()
    } else {
        format!(
            "ScnLightingMod _lightingContribution = {{ lit_rgb, float3(0.0), float3(0.0) }};\n\
             {{\n{}\n}}\n\
             lit_rgb = _lightingContribution.diffuse + _lightingContribution.specular + _lightingContribution.ambient;\n",
            modifiers.lighting_model
        )
    };
    let fragment_mod = if modifiers.fragment.is_empty() {
        String::new()
    } else {
        format!(
            "ScnOutputMod _output = {{ color }};\n{{\n{}\n}}\ncolor = _output.color;\n",
            modifiers.fragment
        )
    };
    whole
        + &format!(
            "fragment float4 solid_color(Point point [[stage_in]], bool from_front [[front_facing]],\n\
                constant Frame& frame [[buffer(1)]], constant Look& look [[buffer(2)]],\n\
                texture2d<float> picture [[texture(0)]], sampler reading [[sampler(0)]] {inputs}) {{\n\
                ScnFrameInfo scn_frame = {{ scn_args._scn_time.x, scn_args._scn_time.y, scn_args._scn_time.z, scn_args._scn_time.w }};\n\
                {aliases}\n\
                Surface surface = surface_of(point, from_front, look);\n\
                {steps}\n\
                float4 found = picture.sample(reading, point.spot);\n\
                if (found.a > 0.0) {{ found.rgb /= found.a; }}\n\
                float3 diffuse_rgb = look.diffuse.rgb * found.rgb * point.color.rgb;\n\
                float alpha = clamp(look.diffuse.a * found.a * point.color.a * look.way.y * surface.solid, 0.0, 1.0);\n\
                ScnSurfaceMod _surface;\n\
                _surface.diffuse = float4(diffuse_rgb, alpha);\n\
                _surface.specular = float4(surface.specular, 1.0);\n\
                _surface.emission = float4(surface.emission, 1.0);\n\
                _surface.multiply = float4(surface.multiply, 1.0);\n\
                _surface.ambient = float4(look.ambient.rgb, 1.0);\n\
                _surface.transparent = float4(surface.solid);\n\
                _surface.normal = surface.normal;\n\
                _surface.position = point.world;\n\
                _surface.diffuseTexcoord = point.spot;\n\
                _surface.shininess = look.shine.x;\n\
                _surface.roughness = surface.rough;\n\
                _surface.metalness = surface.metal;\n\
                _surface.ambientOcclusion = surface.around;\n\
                {surface_mod}\n\
                float3 lit_rgb = diffuse_rgb;\n\
                if (look.way.x < 0.5) {{ lit_rgb = lit(point.world, diffuse_rgb, frame, look, surface); }}\n\
                else if (look.way.x < 1.5) {{ lit_rgb = diffuse_rgb + surface.emission; }}\n\
                {lighting_mod}\n\
                lit_rgb *= surface.multiply;\n\
                if (look.way.x < 1.5 && frame.fog.y > frame.fog.x) {{\n\
                    float share = clamp((length(frame.eye.xyz - point.world) - frame.fog.x) / (frame.fog.y - frame.fog.x), 0.0, 1.0);\n\
                    lit_rgb = mix(lit_rgb, frame.fog_color.rgb, frame.fog.z > 0.0 ? pow(share, frame.fog.z) : 1.0);\n\
                }}\n\
                lit_rgb = clamp(lit_rgb, 0.0, 1.0);\n\
                if (look.channel_solidity.w > 0.5) {{ lit_rgb *= look.channel_solidity.rgb; }}\n\
                float4 color = float4(lit_rgb * alpha, alpha);\n\
                {fragment_mod}\n\
                {holes}\n\
                {output}\n\
            }}\n",
            aliases = modifiers.uniform_aliases,
        )
}
