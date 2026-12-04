package app.slate.phone

import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat

// Android 17 (API 37) drops an app's traffic to the local network unless it holds this; the
// desktop is reached on the Wi-Fi's own addresses, so without it pairing times out.
private const val LOCAL_NETWORK = "android.permission.ACCESS_LOCAL_NETWORK"
private const val LOCAL_NETWORK_SINCE = 37

class MainActivity : TauriActivity() {
  private val askLocalNetwork = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}

  override fun onCreate(savedInstanceState: Bundle?) {
    // No screenshots or screen recording, and a blank thumbnail in Recents.
    window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    if (Build.VERSION.SDK_INT >= LOCAL_NETWORK_SINCE &&
      ContextCompat.checkSelfPermission(this, LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED
    ) {
      askLocalNetwork.launch(LOCAL_NETWORK)
    }
  }
}
