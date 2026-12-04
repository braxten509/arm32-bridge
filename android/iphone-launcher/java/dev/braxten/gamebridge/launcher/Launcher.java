// The screen of an iPhone game's own small app: it opens the game in Game Bridge and closes.
// Built into the launcher template (assets/iphone-launcher.apk, made by tools/build-iphone-launcher.sh) that IphoneApps.kt fills in.
// Uses the game folder written in this app's manifest and starts OpenIphoneGame in Game Bridge.
// Main part: onCreate, which reads the folder and starts the game, or shows a message if Game Bridge is missing.

package dev.braxten.gamebridge.launcher;

import android.app.Activity;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.widget.Toast;

/**
 * An iPhone game's own app: opens the game in Game Bridge, which runs it from
 * its folder (named in this app's manifest), so its saves stay in Game Bridge.
 */
public class Launcher extends Activity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        try {
            ApplicationInfo info = getPackageManager().getApplicationInfo(getPackageName(), PackageManager.GET_META_DATA);
            Intent open = new Intent()
                .setClassName("dev.braxten.gamebridge", "dev.braxten.gamebridge.OpenIphoneGame")
                .putExtra("app", info.metaData.getString("dev.braxten.gamebridge.game"))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(open);
        } catch (Exception error) {
            Toast.makeText(this, "This game opens in Game Bridge, which isn't installed.", Toast.LENGTH_LONG).show();
        }
        finish();
    }
}
