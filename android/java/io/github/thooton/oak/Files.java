package io.github.thooton.oak;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileNotFoundException;

/**
 * Lets the app a file is opened with read it. Not exported: another app reads only the one file it
 * was given, for as long as it was given it (FLAG_GRANT_READ_URI_PERMISSION).
 */
public final class Files extends ContentProvider {
    static Uri uri(File f) {
        return new Uri.Builder().scheme("content").authority("io.github.thooton.oak.files").path(f.getAbsolutePath()).build();
    }

    static String type(File f) {
        String n = f.getName();
        int dot = n.lastIndexOf('.');
        String t = dot < 0 ? null : MimeTypeMap.getSingleton().getMimeTypeFromExtension(n.substring(dot + 1).toLowerCase());
        // (Code and notes: text, which something opens.)
        return t != null ? t : "text/plain";
    }

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        return ParcelFileDescriptor.open(new File(uri.getPath()), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public String getType(Uri uri) {
        return type(new File(uri.getPath()));
    }

    @Override
    public Cursor query(Uri uri, String[] columns, String where, String[] args, String order) {
        File f = new File(uri.getPath());
        MatrixCursor c = new MatrixCursor(new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE});
        c.addRow(new Object[] {f.getName(), f.length()});
        return c;
    }

    @Override
    public Uri insert(Uri uri, ContentValues v) {
        return null;
    }

    @Override
    public int delete(Uri uri, String where, String[] args) {
        return 0;
    }

    @Override
    public int update(Uri uri, ContentValues v, String where, String[] args) {
        return 0;
    }
}
