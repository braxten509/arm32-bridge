// Which request made a result, and each request's answer in one list.
//
// Used by programs that run several requests at once, and by observations to say their source.
// Uses the request types.
//
// Main parts, in order: the descriptor, then the results.
// Written by a script from Apple's declared names.

import Foundation

public enum RequestDescriptor: CustomStringConvertible, Equatable, Sendable, Codable, Hashable {
    case calculateImageAestheticsScoresRequest(CalculateImageAestheticsScoresRequest.Revision)
    case classifyImageRequest(ClassifyImageRequest.Revision)
    case coreMLRequest(CoreMLRequest.Revision)
    case detectAnimalBodyPoseRequest(DetectAnimalBodyPoseRequest.Revision)
    case detectBarcodesRequest(DetectBarcodesRequest.Revision)
    case detectContoursRequest(DetectContoursRequest.Revision)
    case detectDocumentSegmentationRequest(DetectDocumentSegmentationRequest.Revision)
    case detectFaceCaptureQualityRequest(DetectFaceCaptureQualityRequest.Revision)
    case detectFaceLandmarksRequest(DetectFaceLandmarksRequest.Revision)
    case detectFaceRectanglesRequest(DetectFaceRectanglesRequest.Revision)
    case detectHorizonRequest(DetectHorizonRequest.Revision)
    case detectHumanBodyPose3DRequest(DetectHumanBodyPose3DRequest.Revision)
    case detectHumanBodyPoseRequest(DetectHumanBodyPoseRequest.Revision)
    case detectHumanHandPoseRequest(DetectHumanHandPoseRequest.Revision)
    case detectHumanRectanglesRequest(DetectHumanRectanglesRequest.Revision)
    case detectLensSmudgeRequest(DetectLensSmudgeRequest.Revision)
    case detectRectanglesRequest(DetectRectanglesRequest.Revision)
    case detectTextRectanglesRequest(DetectTextRectanglesRequest.Revision)
    case detectTrajectoriesRequest(DetectTrajectoriesRequest.Revision)
    case generateAttentionBasedSaliencyImageRequest(GenerateAttentionBasedSaliencyImageRequest.Revision)
    case generateForegroundInstanceMaskRequest(GenerateForegroundInstanceMaskRequest.Revision)
    case generateImageFeaturePrintRequest(GenerateImageFeaturePrintRequest.Revision)
    case generateIterativeSegmentationRequest(GenerateIterativeSegmentationRequest.Revision)
    case generateObjectnessBasedSaliencyImageRequest(GenerateObjectnessBasedSaliencyImageRequest.Revision)
    case generatePersonInstanceMaskRequest(GeneratePersonInstanceMaskRequest.Revision)
    case generatePersonSegmentationRequest(GeneratePersonSegmentationRequest.Revision)
    case recognizeAnimalsRequest(RecognizeAnimalsRequest.Revision)
    case recognizeDocumentsRequest(RecognizeDocumentsRequest.Revision)
    case recognizeTextRequest(RecognizeTextRequest.Revision)
    case trackHomographicImageRegistrationRequest(TrackHomographicImageRegistrationRequest.Revision)
    case trackObjectRequest(TrackObjectRequest.Revision)
    case trackOpticalFlowRequest(TrackOpticalFlowRequest.Revision)
    case trackRectangleRequest(TrackRectangleRequest.Revision)
    case trackTranslationalImageRegistrationRequest(TrackTranslationalImageRegistrationRequest.Revision)

    public var description: String {
        guard let child = Mirror(reflecting: self).children.first, let label = child.label else { return "" }
        return "\(label.prefix(1).uppercased())\(label.dropFirst()).\(child.value)"
    }
}

public enum VisionResult: Sendable {
    case error(any VisionRequest, any Error)
    case calculateImageAestheticsScores(CalculateImageAestheticsScoresRequest, ImageAestheticsScoresObservation)
    case classifyImage(ClassifyImageRequest, [ClassificationObservation])
    case coreML(CoreMLRequest, [any VisionObservation])
    case detectAnimalBodyPose(DetectAnimalBodyPoseRequest, [AnimalBodyPoseObservation])
    case detectBarcodes(DetectBarcodesRequest, [BarcodeObservation])
    case detectContours(DetectContoursRequest, ContoursObservation)
    case detectDocumentSegmentation(DetectDocumentSegmentationRequest, DetectedDocumentObservation?)
    case detectFaceCaptureQuality(DetectFaceCaptureQualityRequest, [FaceObservation])
    case detectFaceLandmarks(DetectFaceLandmarksRequest, [FaceObservation])
    case detectFaceRectangles(DetectFaceRectanglesRequest, [FaceObservation])
    case detectHorizon(DetectHorizonRequest, HorizonObservation?)
    case detectHumanBodyPose3D(DetectHumanBodyPose3DRequest, [HumanBodyPose3DObservation])
    case detectHumanBodyPose(DetectHumanBodyPoseRequest, [HumanBodyPoseObservation])
    case detectHumanHandPose(DetectHumanHandPoseRequest, [HumanHandPoseObservation])
    case detectHumanRectangles(DetectHumanRectanglesRequest, [HumanObservation])
    case detectLensSmudge(DetectLensSmudgeRequest, SmudgeObservation)
    case detectRectangles(DetectRectanglesRequest, [RectangleObservation])
    case detectTextRectangles(DetectTextRectanglesRequest, [TextObservation])
    case detectTrajectories(DetectTrajectoriesRequest, [TrajectoryObservation])
    case generateAttentionBasedSaliencyImage(GenerateAttentionBasedSaliencyImageRequest, SaliencyImageObservation)
    case generateForegroundInstanceMask(GenerateForegroundInstanceMaskRequest, InstanceMaskObservation?)
    case generateImageFeaturePrint(GenerateImageFeaturePrintRequest, FeaturePrintObservation)
    case generateIterativeSegmentation(GenerateIterativeSegmentationRequest, PixelBufferObservation?)
    case generateObjectnessBasedSaliencyImage(GenerateObjectnessBasedSaliencyImageRequest, SaliencyImageObservation)
    case generatePersonInstanceMask(GeneratePersonInstanceMaskRequest, InstanceMaskObservation?)
    case generatePersonSegmentation(GeneratePersonSegmentationRequest, PixelBufferObservation)
    case recognizeAnimals(RecognizeAnimalsRequest, [RecognizedObjectObservation])
    case recognizeDocuments(RecognizeDocumentsRequest, [DocumentObservation])
    case recognizeText(RecognizeTextRequest, [RecognizedTextObservation])
    case trackHomographicImageRegistration(
        TrackHomographicImageRegistrationRequest,
        ImageHomographicAlignmentObservation)
    case trackObject(TrackObjectRequest, DetectedObjectObservation?)
    case trackOpticalFlow(TrackOpticalFlowRequest, OpticalFlowObservation?)
    case trackRectangle(TrackRectangleRequest, RectangleObservation?)
    case trackTranslationalImageRegistration(
        TrackTranslationalImageRegistrationRequest,
        ImageTranslationAlignmentObservation)
}

extension VisionResult: Equatable, CustomStringConvertible {
    public var description: String {
        guard let child = Mirror(reflecting: self).children.first else { return "" }
        return "\(child.label ?? "")\(child.value)"
    }

    public static func == (lhs: VisionResult, rhs: VisionResult) -> Bool {
        return lhs.description == rhs.description
    }
}
