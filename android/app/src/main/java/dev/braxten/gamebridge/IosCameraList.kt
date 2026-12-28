// The phone's cameras as an iPhone game is told of them, and whether Game Bridge may use them.
// Used by IosGameActivity.kt before a game starts and by IosCamera.kt. The game's side reads the list in
// ios/src/apple/media/video_assets/capture/cameras.rs.
// Main parts: allowed, all, one camera, and its speeds.

package dev.braxten.gamebridge

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.ImageFormat
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CameraMetadata
import android.util.Range
import kotlin.math.PI
import kotlin.math.atan

internal object IosCameraList {
    /** Neither games nor their screens gain from more. */
    private const val WIDEST = 1920
    private const val MOST_FRAMES = 60
    private const val USUAL_FRAMES = 30

    /** About twelve million points, as an iPhone's photos have. */
    private const val WIDEST_PHOTO = 4100

    /** An iPhone's usual lens, for a camera that doesn't tell. */
    private const val USUAL_ANGLE = 65.0

    fun allowed(context: Context) =
        context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

    /** The cameras, one on each line with tabs between its parts (cameras.rs `set_cameras`). */
    fun all(context: Context): String {
        if (!context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)) return ""
        val manager = context.getSystemService(CameraManager::class.java)
        val lines = runCatching { manager.cameraIdList.mapNotNull { line(it, manager.getCameraCharacteristics(it)) } }
        return lines.getOrDefault(emptyList()).joinToString("\n")
    }

    private fun line(
        id: String,
        camera: CameraCharacteristics,
    ): String? {
        val side = camera[CameraCharacteristics.LENS_FACING]
        if (side != CameraMetadata.LENS_FACING_BACK && side != CameraMetadata.LENS_FACING_FRONT) return null
        val isFront = side == CameraMetadata.LENS_FACING_FRONT
        val map = camera[CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP] ?: return null
        val sizes = map.getOutputSizes(ImageFormat.YUV_420_888).orEmpty().filter { it.width <= WIDEST }
        val photos = map.getOutputSizes(ImageFormat.JPEG).orEmpty().filter { it.width <= WIDEST_PHOTO }
        val photo =
            photos.filter { it.width * 3 == it.height * 4 }.maxByOrNull { it.width }
                ?: photos.maxByOrNull { it.width * it.height }
        if (sizes.isEmpty() || photo == null) return null
        val speeds = camera[CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES].orEmpty()
        return listOf(
            id,
            if (isFront) "front" else "back",
            camera[CameraCharacteristics.SENSOR_ORIENTATION] ?: if (isFront) 270 else 90,
            angle(camera),
            camera[CameraCharacteristics.CONTROL_ZOOM_RATIO_RANGE]?.upper ?: 1f,
            if (camera[CameraCharacteristics.FLASH_INFO_AVAILABLE] == true) 1 else 0,
            speeds.maxOfOrNull { it.upper }?.coerceAtMost(MOST_FRAMES) ?: USUAL_FRAMES,
            sizes.joinToString(",") { "${it.width}x${it.height}" },
            "${photo.width}x${photo.height}",
        ).joinToString("\t")
    }

    /** How wide the camera sees, in degrees. */
    private fun angle(camera: CameraCharacteristics): Double {
        val sensor = camera[CameraCharacteristics.SENSOR_INFO_PHYSICAL_SIZE] ?: return USUAL_ANGLE
        val length =
            camera[CameraCharacteristics.LENS_INFO_AVAILABLE_FOCAL_LENGTHS]?.firstOrNull() ?: return USUAL_ANGLE
        return 2 * atan(sensor.width / (2.0 * length)) * 180 / PI
    }

    /** The range of speeds that reaches `frames` a second and may go lowest, for the most light. */
    fun frames(
        camera: CameraCharacteristics,
        frames: Int,
    ): Range<Int>? {
        val ranges = camera[CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES].orEmpty()
        val fitting = ranges.filter { it.upper >= frames }
        return fitting.minWithOrNull(compareBy({ it.upper }, { it.lower })) ?: ranges.maxByOrNull { it.upper }
    }
}
