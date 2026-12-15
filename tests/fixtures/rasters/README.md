# Still-image regression fixtures

The 4 × 4 containers have two frames or pages. The APNG and animated WebP use a red frame followed by blue. The little-endian TIFF has two grayscale directories with sample values 150 and 40. These synthetic files exercise original-image ingestion at the dimensions used by the host exchange fixture.

The 16 × 16 solid green test vector comes from [zune-image issue 496](https://github.com/etemesi254/zune-image/issues/496). Its sequential JPEG frame has three components in separate scans. The expected center is approximately (0, 255, 1). A decoder that reads the center as (0, 105, 0) silently changes the source color.
