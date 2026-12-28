// Reads a body's skeleton as Swift arrays, which Swift 5.2's layer had not yet.
//
// Used by apps that follow bodies, built for iOS 13 and later.
// Uses the skeletons' Objective-C joint lists and the definition's joint names.
//
// Main parts, in order: the definition's parents and places, the number of joints, the solid skeleton's
// joints, and the flat one's.

@_exported import ARKit
import simd

@available(iOS 13, *)
extension ARSkeletonDefinition {
    public var parentIndices: [Int] { __parentIndices.map { $0.intValue } }

    public func index(for jointName: ARSkeleton.JointName) -> Int { __index(forJointName: jointName) }
}

@available(iOS 13, *)
extension ARSkeleton {
    public var jointCount: Int { Int(__jointCount) }

    // A joint's place in the lists, or nil for a name the skeleton does not have.
    fileprivate func place(of jointName: ARSkeleton.JointName) -> Int? {
        let index = definition.index(for: jointName)
        return index >= 0 && index < jointCount ? index : nil
    }
}

@available(iOS 13, *)
extension ARSkeleton3D {
    public var jointModelTransforms: [simd_float4x4] {
        Array(UnsafeBufferPointer(start: __jointModelTransforms, count: jointCount))
    }

    public var jointLocalTransforms: [simd_float4x4] {
        Array(UnsafeBufferPointer(start: __jointLocalTransforms, count: jointCount))
    }

    public func modelTransform(for jointName: ARSkeleton.JointName) -> simd_float4x4? {
        place(of: jointName).map { __jointModelTransforms[$0] }
    }

    public func localTransform(for jointName: ARSkeleton.JointName) -> simd_float4x4? {
        place(of: jointName).map { __jointLocalTransforms[$0] }
    }
}

@available(iOS 13, *)
extension ARSkeleton2D {
    public var jointLandmarks: [simd_float2] {
        Array(UnsafeBufferPointer(start: __jointLandmarks, count: jointCount))
    }

    public func landmark(for jointName: ARSkeleton.JointName) -> simd_float2? {
        place(of: jointName).map { __jointLandmarks[$0] }
    }
}
