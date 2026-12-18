package com.s00d.subly

import android.os.Bundle
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import com.s00d.subly.widget.WidgetSnapshotNotifier

class MainActivity : TauriActivity() {
  companion object {
    init {
      System.loadLibrary("subly_lib")
    }
  }

  /** Stores the JVM for Rust widget reloads; see widget_snapshot.rs. tao registers ndk-context. */
  private external fun nativeInitWidgetBridge(): Int

  override fun onCreate(savedInstanceState: Bundle?) {
    installSplashScreen()
    // No enableEdgeToEdge(): it calls Window.setStatusBarColor/setNavigationBarColor, which Play
    // flags as unsupported on Android 15. Edge-to-edge is enforced there anyway (targetSdk 36),
    // and the insets listener below keeps content inside the system bars.
    nativeInitWidgetBridge()
    super.onCreate(savedInstanceState)
    WidgetSnapshotNotifier.init(this)
    // Older System WebViews report env(safe-area-inset-*) as 0 under edge-to-edge,
    // so the header slid under the status bar. Keep content inside the system bars.
    ViewCompat.setOnApplyWindowInsetsListener(findViewById(android.R.id.content)) { view, insets ->
      val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
      val ime = insets.getInsets(WindowInsetsCompat.Type.ime())
      view.setPadding(bars.left, bars.top, bars.right, maxOf(bars.bottom, ime.bottom))
      WindowInsetsCompat.CONSUMED
    }
  }

  override fun onResume() {
    super.onResume()
    WidgetSnapshotNotifier.requestRefresh(this)
  }
}
