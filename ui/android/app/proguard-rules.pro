# Keep classes and methods invoked from Rust (`libofo_ffi.so`) via JNI.
-keep class org.ofo.ofo_ozi.OfoDeviceRinger {
    *;
}
-keep class org.ofo.ofo_ozi.OfoDeviceRingStopReceiver {
    *;
}
-keep class org.ofo.ofo_ozi.OfoAudioMedia {
    *;
}
-keep class org.ofo.ofo_ozi.OfoOziKeystoreEnvelope {
    *;
}
