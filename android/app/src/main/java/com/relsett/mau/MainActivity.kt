package com.relsett.mau

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import com.relsett.mau.ui.MauRoot
import com.relsett.mau.ui.MauTheme

class MainActivity : ComponentActivity() {
    private lateinit var model: AppModel

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        model = (application as MauApplication).model(Launch.from(intent), fresh = savedInstanceState == null)
        setContent {
            MauTheme { MauRoot(model) }
        }
    }

    override fun onResume() {
        super.onResume()
        model.wake()
        Voice.get(this).foreground(model.demo.value ?: model)
    }

    override fun onStop() {
        super.onStop()
        model.didEnterBackground()
        Voice.get(this).background()
    }
}
