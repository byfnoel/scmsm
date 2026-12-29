# Raspberry Pi 3 Model B v1.2 wiring

The D-SUN PIR and 3-pin DHT11 are the platform's physical sensors.
Power off the Pi before wiring. Raspberry Pi GPIO is 3.3 V only; never connect
a 5 V signal to a GPIO pin.

| Component | Sensor connection | Pi physical pin | GPIO |
| --- | --- | ---: | --- |
| D-SUN PIR | VCC | Follow the sensor label | — |
| D-SUN PIR | GND | 6 | — |
| D-SUN PIR | OUT | 11 | GPIO17 |
| 3-pin DHT11 | VCC / `+` | 1 (3.3 V) | — |
| 3-pin DHT11 | GND / `-` | 9 | — |
| 3-pin DHT11 | DATA / `S` | 7 | GPIO4 |

Follow the labels printed on each board; pin order varies. Verify the PIR OUT
voltage is safe for 3.3 V GPIO before connecting it. Share ground between the
sensors and Pi. Three-pin DHT11 modules usually include a pull-up; add a
4.7–10 kΩ pull-up between DATA and 3.3 V only if the module does not have one.
Allow the PIR to warm up after power-on.

To run the site on the Pi, install Rust, Node.js 20.19+ (or 22.12+) and npm,
then follow [`raspberry-pi-startup.md`](raspberry-pi-startup.md). The device
process communicates with the Rust API over local HTTP and the API stores
telemetry in SQLite.
