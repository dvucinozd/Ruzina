//! Bounded management upload identities. The server owns the lease, the backend
//! owns staging. Only finish may publish a config/profile or boot candidate.
use crate::{
    HttpStatus,
    http::{Method, Request},
    parse, profile,
    router::{self, Route},
};

/// The longest firmware bundle: the signed header and a 6 MiB image, an A/B slot's size.
pub const OTA_BUNDLE_MAX: usize = 188 + 0x60_0000;

#[derive(Clone, Copy, Debug)]
pub enum UploadKind {
    Config,
    Profile(profile::UploadRequest),
    /// A firmware bundle. `older`: the page asked, and the owner confirmed, to install a
    /// build no newer than the one running (`?older=1`).
    Ota {
        older: bool,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UploadLease(pub(crate) u64);
pub(crate) struct Active {
    pub lease: UploadLease,
    pub remaining: usize,
}

pub fn kind(request: &Request<'_>) -> Result<Option<UploadKind>, HttpStatus> {
    let route = router::route(request.method, request.path).ok();
    // The only query an upload takes is a firmware's confirmed downgrade.
    let older = route == Some(Route::OtaUpload) && request.query == "older=1";
    if matches!(
        route,
        Some(Route::OtaConfigSet | Route::ControllerProfileUpload | Route::OtaUpload)
    ) && !request.query.is_empty()
        && !older
    {
        return Err(HttpStatus::BadRequest);
    }
    let kind = match route {
        Some(Route::OtaConfigSet) => {
            if !parse::body_length_allowed(parse::BodyKind::Json, request.content_length) {
                return Err(HttpStatus::PayloadTooLarge);
            }
            if request.content_type != Some("application/json") {
                return Err(HttpStatus::BadRequest);
            }
            UploadKind::Config
        }
        Some(Route::ControllerProfileUpload) => {
            if request.content_type != Some("application/octet-stream") {
                return Err(HttpStatus::BadRequest);
            }
            UploadKind::Profile(
                profile::admit_upload(
                    request.profile_id,
                    request.profile_overwrite,
                    request.content_length,
                    false,
                )
                .map_err(|e| e.status())?,
            )
        }
        Some(Route::OtaUpload) => {
            if !(212..=OTA_BUNDLE_MAX).contains(&request.content_length) {
                return Err(HttpStatus::PayloadTooLarge);
            }
            if request.content_type != Some("application/octet-stream") {
                return Err(HttpStatus::BadRequest);
            }
            UploadKind::Ota { older }
        }
        _ => return Ok(None),
    };
    if request.method != Method::Post {
        return Ok(None);
    }
    Ok(Some(kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! ota {
        ($target:literal) => {
            kind(
                &crate::http::parse_request(
                    concat!(
                        "POST ",
                        $target,
                        " HTTP/1.1\r\nContent-Type: application/octet-stream\r\nContent-Length: 300\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .unwrap(),
            )
        };
    }

    #[test]
    fn a_firmware_upload_takes_only_the_confirmed_downgrade_as_its_query() {
        assert!(matches!(
            ota!("/api/ota/p4"),
            Ok(Some(UploadKind::Ota { older: false }))
        ));
        assert!(matches!(
            ota!("/api/ota/p4?older=1"),
            Ok(Some(UploadKind::Ota { older: true }))
        ));
        assert_eq!(
            ota!("/api/ota/p4?older=0").err(),
            Some(HttpStatus::BadRequest)
        );
        assert_eq!(
            ota!("/api/ota/p4?older=1&x=1").err(),
            Some(HttpStatus::BadRequest)
        );
        assert_eq!(ota!("/api/ota/p4?x=1").err(), Some(HttpStatus::BadRequest));
    }
}
