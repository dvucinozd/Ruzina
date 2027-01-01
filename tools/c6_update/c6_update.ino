// Brings the JC1060's Wi-Fi chip (ESP32-C6) to ESP-Hosted 2.12.11, the version Ruzina is built for.
//
// It runs on the ESP32-P4 in place of Ruzina: it joins your Wi-Fi, downloads Espressif's own C6
// firmware, sends it to the C6 over the board's SDIO bus, and starts it only if its SHA-256 is the
// one below. Steps and warnings: docs/boards/JC1060_C6_WIFI_FIRMWARE.md. Install Ruzina afterwards.
#include <Arduino.h>
#include <HTTPClient.h>
#include <NetworkClientSecure.h>
#include <SHA2Builder.h>
#include <WiFi.h>
#include "esp32-hal-hosted.h"

const char *ssid = "your-network";       // a 2.4 GHz network with internet
const char *password = "your-password";

const char *URL = "https://espressif.github.io/arduino-esp32/hosted/esp32c6-v2.12.11.bin";
const char *SHA256 = "5b05e1530e122881ffeeea3ce2e930963cef6fcc79f930cf0994bf9cb9d709cb";
const int SIZE = 1226800;

static uint8_t buffer[2048];

static bool isCurrent() {
  uint32_t major = 0, minor = 0, patch = 0;
  hostedHasUpdate();  // reads the C6's version
  hostedGetSlaveVersion(&major, &minor, &patch);
  Serial.printf("C6 firmware: %u.%u.%u\n", (unsigned)major, (unsigned)minor, (unsigned)patch);
  return major == 2 && minor == 12 && patch == 11;
}

static bool sendFirmware(NetworkClient *stream) {
  SHA256Builder hash;
  hash.begin();
  int left = SIZE;
  uint32_t last = millis();
  while (left > 0) {
    size_t ready = stream->available();
    if (ready == 0) {
      if (millis() - last > 20000) {
        Serial.println("\nThe download stopped.");
        return false;
      }
      delay(1);
      continue;
    }
    int got = stream->readBytes(buffer, min(min(ready, sizeof buffer), (size_t)left));
    hash.add(buffer, got);
    if (!hostedWriteUpdate(buffer, got)) {
      Serial.println("\nThe C6 refused the data.");
      return false;
    }
    left -= got;
    last = millis();
    Serial.print(".");
  }
  hash.calculate();
  Serial.println();
  if (!hash.toString().equalsIgnoreCase(SHA256)) {
    Serial.println("Wrong SHA-256.");
    return false;
  }
  return hostedEndUpdate() && hostedActivateUpdate();
}

static bool update() {
  NetworkClientSecure client;
  client.setInsecure();  // the SHA-256 above is what decides, not the server's certificate
  HTTPClient https;
  if (!https.begin(client, URL) || https.GET() != HTTP_CODE_OK || https.getSize() != SIZE) {
    Serial.println("The download did not start.");
    return false;
  }
  if (!hostedBeginUpdate()) {
    Serial.println("The C6 did not accept an update.");
    return false;
  }
  return sendFirmware(https.getStreamPtr());
}

void setup() {
  Serial.begin(115200);
  delay(3000);
  WiFi.STA.begin();
  if (isCurrent()) {
    Serial.println("DONE: the C6 is up to date. Install Ruzina now.");
    return;
  }
  WiFi.STA.connect(ssid, password);
  Serial.print("Joining the network");
  while (WiFi.STA.status() != WL_CONNECTED) {
    delay(500);
    Serial.print(".");
  }
  Serial.println("\nSending the firmware. Do not unplug the board.");
  if (update()) {
    Serial.println("Sent. Restarting to read the version again.");
    delay(1000);
    ESP.restart();
  }
  Serial.println("NOT UPDATED: the C6 keeps its old firmware. Press RESET to try again.");
}

void loop() {
  delay(1000);
}
