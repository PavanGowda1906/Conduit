package com.conduit.companion

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.graphics.drawable.ColorDrawable
import android.hardware.camera2.CameraAccessException
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.Image
import android.media.ImageReader
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.util.Size
import android.view.Surface
import android.view.TextureView
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.core.content.ContextCompat
import com.conduit.companion.ui.CompanionTheme
import com.conduit.companion.ui.DisplayMotion
import com.conduit.companion.ui.QrPairScreen
import com.conduit.companion.ui.QrPairUi
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import java.util.concurrent.Executors
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit

/**
 * Out-of-band Mac-displays-QR -> Phone-scans-QR pairing screen using Android `Camera2` +
 * pure FOSS `com.google.zxing:core` (Apache 2.0, zero Play Services / zero telemetry), plus a
 * manual URI paste fallback.
 */
class QrPairActivity : ComponentActivity(), QrPairUi {
    private val pairingExecutor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "conduit-qr-pair").apply { isDaemon = true }
    }
    private val cameraOpenCloseLock = Semaphore(1)

    private lateinit var textureView: TextureView

    // Compose UI state (main thread only).
    override var statusMessage by mutableStateOf("")
        private set
    override var cameraGranted by mutableStateOf(false)
        private set
    override var showTorch by mutableStateOf(false)
        private set
    override var torchOn by mutableStateOf(false)
        private set
    override var submitting by mutableStateOf(false)
        private set
    override var pairedName by mutableStateOf<String?>(null)
        private set
    override var pairedSas by mutableStateOf<String?>(null)
        private set
    override var manualUri by mutableStateOf("")
    override var confirmReplace by mutableStateOf(false)
        private set
    override var canRetry by mutableStateOf(false)
        private set

    /** R-70: the code that just failed (or whose replace prompt was cancelled). Main thread only. */
    private val submitGate = QrSubmitGate()

    /** F-01: the scanned code waiting for "Replace" while a pairing is already stored. Main thread. */
    private var pendingReplaceUri: String? = null
    private val permissionRouter = PermissionRouter(this)

    private var cameraThread: HandlerThread? = null
    private var cameraHandler: Handler? = null
    private var cameraDevice: CameraDevice? = null
    private var captureSession: CameraCaptureSession? = null
    private var previewSurface: Surface? = null
    private var imageReader: ImageReader? = null
    private var previewSize: Size = Size(1280, 960)
    private var decodeSize: Size = Size(1280, 960)
    private var sensorOrientation: Int = 90
    private var chosenAfMode: Int? = CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE
    private var hasFlash: Boolean = false
    private var torchEnabled: Boolean = false

    @Volatile
    private var pairingInProgress = false

    @Volatile
    private var pairedDone = false

    @Volatile
    private var lastDecodeMs = 0L

    private val qrReader = MultiFormatReader().apply {
        setHints(
            mapOf(
                DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                DecodeHintType.TRY_HARDER to true,
            ),
        )
    }

    private val requestCameraPermission =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            // Only a tap on "Allow camera" can route to App info; the request on entry never does.
            permissionRouter.afterResult(Manifest.permission.CAMERA, granted, R.string.permission_settings_camera)
            updatePermissionUi()
            if (granted && textureView.isAvailable && !pairedDone) {
                openCamera()
            }
        }

    private val surfaceListener = object : TextureView.SurfaceTextureListener {
        override fun onSurfaceTextureAvailable(surface: SurfaceTexture, width: Int, height: Int) {
            configureTransform(width, height)
            if (hasCameraPermission() && !pairedDone) {
                openCamera()
            }
        }

        override fun onSurfaceTextureSizeChanged(surface: SurfaceTexture, width: Int, height: Int) {
            configureTransform(width, height)
        }

        override fun onSurfaceTextureDestroyed(surface: SurfaceTexture): Boolean = true

        override fun onSurfaceTextureUpdated(surface: SurfaceTexture) = Unit
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        title = getString(R.string.qr_pair_title)
        // Task 15: high refresh only while something moves; the scanning PulseDot does not count.
        DisplayMotion.enableTouchBoost(this)
        motion.boost()
        statusMessage = getString(R.string.qr_pair_scanning)
        textureView = TextureView(this).apply {
            addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
                val newW = right - left
                val newH = bottom - top
                if (newW != oldRight - oldLeft || newH != oldBottom - oldTop) {
                    configureTransform(newW, newH)
                }
            }
        }
        var darkBars: Boolean? = null
        setContent {
            CompanionTheme {
                val palette = it.palette
                LaunchedEffect(palette.isDark, palette.surface) {
                    if (darkBars != palette.isDark) {
                        darkBars = palette.isDark
                        val style = if (palette.isDark) SystemBarStyle.dark(Color.TRANSPARENT) else SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
                        enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
                    }
                    window.setBackgroundDrawable(ColorDrawable(palette.surface.toArgb()))
                }
                QrPairScreen(this, textureView)
            }
        }

        if (!hasCameraPermission()) {
            requestCameraPermission.launch(Manifest.permission.CAMERA)
        }
    }

    override fun onResume() {
        super.onResume()
        startCameraThread()
        updatePermissionUi()
        if (!pairedDone) {
            if (textureView.isAvailable) {
                configureTransform(textureView.width, textureView.height)
                if (hasCameraPermission()) {
                    openCamera()
                }
            } else {
                textureView.surfaceTextureListener = surfaceListener
            }
        }
    }

    override fun onPause() {
        closeCamera()
        stopCameraThread()
        motion.stop()
        super.onPause()
    }

    private val motion by lazy { DisplayMotion.boosterFor(this, Handler(Looper.getMainLooper())) }

    override fun dispatchTouchEvent(ev: android.view.MotionEvent?): Boolean {
        motion.boost()
        return super.dispatchTouchEvent(ev)
    }

    override fun onDestroy() {
        pairingExecutor.shutdownNow()
        super.onDestroy()
    }

    private fun hasCameraPermission(): Boolean =
        ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

    private fun updatePermissionUi() {
        val granted = hasCameraPermission()
        cameraGranted = granted
        if (!granted && !pairedDone && !pairingInProgress) {
            statusMessage = getString(R.string.qr_pair_camera_denied)
        } else if (granted && !pairedDone && !pairingInProgress && !submitGate.hasBlocked) {
            statusMessage = getString(R.string.qr_pair_scanning)
        }
    }

    // MARK: QrPairUi

    override fun requestCamera() {
        permissionRouter.beforeLaunch(Manifest.permission.CAMERA)
        requestCameraPermission.launch(Manifest.permission.CAMERA)
    }

    override fun submitManual() {
        val entered = manualUri.trim()
        if (entered.isEmpty() || pairingInProgress) return
        // Typing or pasting a code is an explicit request, even for the one that just failed.
        submitGate.reset()
        canRetry = false
        submitPairingUri(entered)
    }

    override fun retryScan() {
        if (pairingInProgress || pairedDone) return
        submitGate.reset()
        canRetry = false
        statusMessage = getString(R.string.qr_pair_scanning)
    }

    override fun confirmReplacePairing() {
        val uri = pendingReplaceUri ?: return
        pendingReplaceUri = null
        confirmReplace = false
        pairingInProgress = false
        submitPairingUri(uri, replaceConfirmed = true)
    }

    override fun cancelReplacePairing() {
        val uri = pendingReplaceUri ?: return
        pendingReplaceUri = null
        confirmReplace = false
        pairingInProgress = false
        submitting = false
        // The QR is probably still in frame: don't ask again on the next decode tick.
        submitGate.block(uri)
        canRetry = true
        statusMessage = getString(R.string.qr_pair_replace_kept)
    }

    override fun toggleTorchClicked() = toggleTorch()

    override fun done() = finish()

    private fun startCameraThread() {
        if (cameraThread != null) return
        cameraThread = HandlerThread("conduit-qr-camera").apply { start() }
        cameraHandler = Handler(cameraThread!!.looper)
    }

    private fun stopCameraThread() {
        cameraThread?.quitSafely()
        runCatching { cameraThread?.join(500) }
        cameraThread = null
        cameraHandler = null
    }

    @SuppressLint("MissingPermission")
    private fun openCamera() {
        if (!hasCameraPermission() || cameraDevice != null || pairedDone) return
        val handler = cameraHandler ?: return
        val manager = getSystemService(CameraManager::class.java) ?: return
        val cameraId = selectCameraId(manager) ?: run {
            statusMessage = getString(R.string.qr_pair_no_camera)
            return
        }
        try {
            if (!cameraOpenCloseLock.tryAcquire(1500, TimeUnit.MILLISECONDS)) return
            val chars = manager.getCameraCharacteristics(cameraId)
            sensorOrientation = chars.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90
            hasFlash = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true
            val afModes = chars.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES) ?: IntArray(0)
            chosenAfMode = when {
                afModes.contains(CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE) ->
                    CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE
                afModes.contains(CaptureRequest.CONTROL_AF_MODE_AUTO) ->
                    CaptureRequest.CONTROL_AF_MODE_AUTO
                else -> null
            }

            val map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
            val surfaceChoices = map?.getOutputSizes(SurfaceTexture::class.java).orEmpty()
                .map { CameraPreviewTransform.PreviewSize(it.width, it.height) }
            val yuvChoices = map?.getOutputSizes(ImageFormat.YUV_420_888).orEmpty()
                .map { CameraPreviewTransform.PreviewSize(it.width, it.height) }
            val chosen = CameraPreviewTransform.chooseOptimalSizes(surfaceChoices, yuvChoices)
            previewSize = Size(chosen.previewSize.width, chosen.previewSize.height)
            decodeSize = Size(chosen.decodeSize.width, chosen.decodeSize.height)

            runOnUiThread {
                showTorch = hasFlash && !pairedDone
                configureTransform(textureView.width, textureView.height)
            }

            imageReader?.close()
            imageReader = ImageReader.newInstance(decodeSize.width, decodeSize.height, ImageFormat.YUV_420_888, 2).apply {
                setOnImageAvailableListener({ reader ->
                    val image = runCatching { reader.acquireLatestImage() }.getOrNull() ?: return@setOnImageAvailableListener
                    try {
                        onPreviewFrame(image)
                    } finally {
                        image.close()
                    }
                }, handler)
            }

            manager.openCamera(
                cameraId,
                object : CameraDevice.StateCallback() {
                    override fun onOpened(camera: CameraDevice) {
                        cameraOpenCloseLock.release()
                        cameraDevice = camera
                        createPreviewSession(camera)
                    }

                    override fun onDisconnected(camera: CameraDevice) {
                        cameraOpenCloseLock.release()
                        camera.close()
                        cameraDevice = null
                    }

                    override fun onError(camera: CameraDevice, error: Int) {
                        cameraOpenCloseLock.release()
                        camera.close()
                        cameraDevice = null
                        runOnUiThread {
                            if (!pairedDone) {
                                statusMessage = getString(R.string.qr_pair_camera_error)
                            }
                        }
                    }
                },
                handler,
            )
        } catch (_: CameraAccessException) {
            cameraOpenCloseLock.release()
            statusMessage = getString(R.string.qr_pair_camera_error)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
        }
    }

    private fun createPreviewSession(camera: CameraDevice) {
        val surfaceTexture = textureView.surfaceTexture ?: return
        val handler = cameraHandler ?: return
        val readerSurface = imageReader?.surface ?: return
        surfaceTexture.setDefaultBufferSize(previewSize.width, previewSize.height)
        previewSurface?.release()
        val targetPreviewSurface = Surface(surfaceTexture)
        previewSurface = targetPreviewSurface

        runOnUiThread { configureTransform(textureView.width, textureView.height) }

        runCatching {
            val requestBuilder = buildPreviewRequestBuilder(camera, targetPreviewSurface, readerSurface)
            @Suppress("DEPRECATION")
            camera.createCaptureSession(
                listOf(targetPreviewSurface, readerSurface),
                object : CameraCaptureSession.StateCallback() {
                    override fun onConfigured(session: CameraCaptureSession) {
                        if (cameraDevice == null || pairedDone) return
                        captureSession = session
                        runCatching {
                            session.setRepeatingRequest(requestBuilder.build(), null, handler)
                        }
                    }

                    override fun onConfigureFailed(session: CameraCaptureSession) = Unit
                },
                handler,
            )
        }
    }

    private fun buildPreviewRequestBuilder(
        camera: CameraDevice,
        targetPreviewSurface: Surface,
        readerSurface: Surface?,
    ): CaptureRequest.Builder = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
        addTarget(targetPreviewSurface)
        if (readerSurface != null) {
            addTarget(readerSurface)
        }
        set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO)
        chosenAfMode?.let { set(CaptureRequest.CONTROL_AF_MODE, it) }
        set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON)
        set(
            CaptureRequest.FLASH_MODE,
            if (torchEnabled && hasFlash) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF,
        )
    }

    private fun toggleTorch() {
        val camera = cameraDevice ?: return
        val session = captureSession ?: return
        val pSurface = previewSurface ?: return
        val handler = cameraHandler ?: return
        if (!hasFlash) return

        torchEnabled = !torchEnabled
        torchOn = torchEnabled
        runCatching {
            val builder = buildPreviewRequestBuilder(camera, pSurface, imageReader?.surface)
            session.setRepeatingRequest(builder.build(), null, handler)
        }
    }

    private fun closeCamera() {
        torchEnabled = false
        runCatching {
            cameraOpenCloseLock.acquire()
            runCatching { captureSession?.close() }
            captureSession = null
            runCatching { cameraDevice?.close() }
            cameraDevice = null
            runCatching { imageReader?.close() }
            imageReader = null
            runCatching { previewSurface?.release() }
            previewSurface = null
        }
        runCatching { cameraOpenCloseLock.release() }
    }

    private fun onPreviewFrame(image: Image) {
        if (pairingInProgress || pairedDone) return
        val now = System.currentTimeMillis()
        if (now - lastDecodeMs < DECODE_THROTTLE_MS) return
        lastDecodeMs = now

        val yPlane = image.planes.firstOrNull() ?: return
        val width = image.width
        val height = image.height
        val packedY = CameraPreviewTransform.unpackYPlane(
            buffer = yPlane.buffer,
            width = width,
            height = height,
            rowStride = yPlane.rowStride,
            pixelStride = yPlane.pixelStride,
        )

        val text = try {
            val source = PlanarYUVLuminanceSource(packedY, width, height, 0, 0, width, height, false)
            qrReader.decodeWithState(BinaryBitmap(HybridBinarizer(source))).text.trim()
        } catch (_: ReaderException) {
            null
        } finally {
            qrReader.reset()
        } ?: return

        if (text.startsWith("conduit://pair?")) {
            runOnUiThread { submitFromCamera(text) }
        }
    }

    private fun submitFromCamera(rawUri: String) {
        if (pairingInProgress || pairedDone || confirmReplace) return
        // R-70: the code that just failed is not retried until a different code or "Try again".
        if (!submitGate.admitFromCamera(rawUri)) return
        canRetry = false
        submitPairingUri(rawUri)
    }

    private fun submitPairingUri(rawUri: String, replaceConfirmed: Boolean = false) {
        if (pairingInProgress || pairedDone) return
        pairingInProgress = true
        submitting = true
        statusMessage = getString(R.string.qr_pair_connecting)

        val appCtx = applicationContext
        val deviceName = Build.MODEL.orEmpty().ifBlank { "Android" }.take(64)
        // F-51: a submit racing onDestroy's shutdownNow() must not crash with RejectedExecutionException.
        val queued = BackgroundWork.tryExecute(pairingExecutor) {
            try {
                // F-01: an existing pairing is replaced only after the user confirms, and before
                // the Mac is contacted, so "Keep current" leaves both sides exactly as they were.
                val paired = PairingReplacePolicy.pairIfAllowed({ hasStoredPairing(appCtx) }, replaceConfirmed) {
                    val creds = PairingClient.pair(rawUri, deviceName, routeBinder = lanRouteBinder(appCtx))
                    try {
                        SecureKeyStore(appCtx.filesDir).save(
                            sessionKey = creds.sessionKey,
                            peerId = creds.peerId,
                            deviceName = creds.deviceName,
                        )
                        creds.deviceName to creds.sasCode
                    } finally {
                        creds.wipe()
                    }
                }
                if (paired == null) {
                    runOnUiThread {
                        if (pairedDone) return@runOnUiThread
                        // pairingInProgress stays true: the camera submits nothing while asking.
                        pendingReplaceUri = rawUri
                        confirmReplace = true
                        submitting = false
                        statusMessage = getString(R.string.qr_pair_replace_title)
                    }
                    return@tryExecute
                }
                val (peerName, sasCode) = paired
                // Sessions and handshakes on the previous key are revoked before anything else.
                CompanionService.onCredentialsSaved(appCtx)

                // Wireless Mode on (durably), then start / reload CompanionService so it drops the
                // old-key session, rebinds 0.0.0.0:27777 and advertises NSD before the Mac dials in.
                CompanionPrefs.persistWirelessEnabled(appCtx, enabled = true, commitNow = true)
                CompanionService.start(appCtx, reloadWireless = true, credentialsChanged = true)
                PairingSessionManager.refreshAsync(appCtx)

                runOnUiThread {
                    pairedDone = true
                    pairingInProgress = false
                    submitting = false
                    closeCamera()
                    showTorch = false
                    torchOn = false
                    statusMessage = getString(R.string.qr_pair_success, peerName)
                    pairedName = peerName
                    pairedSas = sasCode
                    setResult(RESULT_OK)
                }
            } catch (e: Exception) {
                runOnUiThread {
                    pairingInProgress = false
                    submitting = false
                    submitGate.block(rawUri)
                    canRetry = true
                    statusMessage = getString(
                        R.string.qr_pair_failed,
                        e.message?.take(120) ?: "Unable to connect to Mac",
                    )
                }
            }
        }
        if (!queued) {
            pairingInProgress = false
            submitting = false
        }
    }

    private fun configureTransform(viewWidth: Int, viewHeight: Int) {
        @Suppress("DEPRECATION")
        val rotation = windowManager.defaultDisplay?.rotation ?: Surface.ROTATION_0
        val spec = CameraPreviewTransform.computeCenterCropSpec(
            viewWidth = viewWidth.toFloat(),
            viewHeight = viewHeight.toFloat(),
            bufferWidth = previewSize.width.toFloat(),
            bufferHeight = previewSize.height.toFloat(),
            sensorOrientation = sensorOrientation,
            surfaceRotation = rotation,
        ) ?: return

        val matrix = Matrix().apply {
            setScale(spec.matrixScaleX, spec.matrixScaleY, spec.pivotX, spec.pivotY)
            if (spec.rotationDegrees != 0f) {
                postRotate(spec.rotationDegrees, spec.pivotX, spec.pivotY)
            }
        }
        textureView.setTransform(matrix)
    }

    private fun selectCameraId(manager: CameraManager): String? {
        val ids = runCatching { manager.cameraIdList }.getOrNull() ?: return null
        for (id in ids) {
            val facing = runCatching {
                manager.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING)
            }.getOrNull()
            if (facing == CameraCharacteristics.LENS_FACING_BACK) return id
        }
        return ids.firstOrNull()
    }

    private companion object {
        const val DECODE_THROTTLE_MS = 120L

        /** Reads the store off the main thread; an unreadable store counts as "not paired". */
        fun hasStoredPairing(context: Context): Boolean {
            val creds = SecureKeyStore(context.filesDir).load() ?: return false
            creds.wipe()
            return true
        }

        /**
         * Binds pairing sockets to the Android `Network` that owns the subnet-matched interface
         * (Wi-Fi client case). A null interface name means "any Wi-Fi or Ethernet network" and is
         * used only when no local subnet contains the Mac. Hotspot SoftAP interfaces have no
         * `Network`; for those PairingClient's source-address bind is sufficient.
         */
        fun lanRouteBinder(context: Context): PairingClient.RouteBinder {
            val cm = context.getSystemService(ConnectivityManager::class.java)
                ?: return PairingClient.RouteBinder.NONE
            return PairingClient.RouteBinder { socket, interfaceName ->
                @Suppress("DEPRECATION") // allNetworks is the only synchronous enumeration API
                val networks = runCatching { cm.allNetworks.toList() }.getOrDefault(emptyList())
                val target = networks.firstOrNull { network ->
                    val caps = cm.getNetworkCapabilities(network) ?: return@firstOrNull false
                    if (caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) return@firstOrNull false
                    if (interfaceName != null) {
                        cm.getLinkProperties(network)?.interfaceName == interfaceName
                    } else {
                        caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
                    }
                } ?: return@RouteBinder false
                runCatching { target.bindSocket(socket) }.isSuccess
            }
        }
    }
}
