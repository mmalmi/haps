package to.iris.hapstore.fixturestore;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInstaller;
import android.os.Bundle;
import android.widget.Button;
import java.io.InputStream;
import java.io.OutputStream;

/** Independent, offline installer for the single APK packaged inside this acceptance fixture. */
public final class FixtureStore extends Activity {
    private static FixtureStore foreground;
    private Button button;

    @Override public void onStart() {
        super.onStart();
        foreground = this;
    }

    @Override public void onStop() {
        if (foreground == this) foreground = null;
        super.onStop();
    }

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        button = new Button(this);
        button.setText("Install test package");
        button.setOnClickListener(v -> {
            button.setEnabled(false);
            try {
                installFixture();
            } catch (Exception failure) {
                button.setText(failure.toString());
            }
        });
        setContentView(button);
    }

    private void installFixture() throws Exception {
        PackageInstaller installer = getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(
                PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setAppPackageName("to.iris.hapstore.fixture");
        params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED);
        int id = installer.createSession(params);
        try (PackageInstaller.Session session = installer.openSession(id)) {
            try (InputStream apk = getAssets().open("fixture.apk");
                 OutputStream output = session.openWrite("base.apk", 0, -1)) {
                byte[] buffer = new byte[16384];
                for (int n; (n = apk.read(buffer)) != -1;) {
                    output.write(buffer, 0, n);
                }
                session.fsync(output);
            }
            Intent result = new Intent(this, Result.class);
            PendingIntent callback = PendingIntent.getBroadcast(this, id, result,
                    PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE);
            session.commit(callback.getIntentSender());
        } catch (Exception failure) {
            installer.abandonSession(id);
            throw failure;
        }
    }

    public static final class Result extends BroadcastReceiver {
        @Override public void onReceive(Context context, Intent result) {
            FixtureStore store = foreground;
            if (store == null) return;
            int status = result.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
            if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                Intent confirmation = result.getParcelableExtra(Intent.EXTRA_INTENT);
                if (confirmation == null) confirmation = result.getParcelableExtra("android.content.pm.extra.INTENT");
                if (confirmation != null) {
                    store.startActivity(confirmation);
                } else {
                    store.button.setText("Android did not supply the install dialog.");
                }
            } else {
                store.button.setText(status == PackageInstaller.STATUS_SUCCESS ? "Test package installed" :
                        "Android declined the fixture: " + result.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE));
            }
        }
    }
}
