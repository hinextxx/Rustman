use prost::Message;
use prost_reflect::MessageDescriptor;
use rustman_protocol_api::grpc::MAX_GRPC_MESSAGE_BYTES;
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::Status;

pub struct JsonCodec {
    pub input: MessageDescriptor,
    pub output: MessageDescriptor,
}
pub struct JsonEncoder(MessageDescriptor);
pub struct JsonDecoder(MessageDescriptor);
impl Codec for JsonCodec {
    type Encode = String;
    type Decode = String;
    type Encoder = JsonEncoder;
    type Decoder = JsonDecoder;
    fn encoder(&mut self) -> Self::Encoder {
        JsonEncoder(self.input.clone())
    }
    fn decoder(&mut self) -> Self::Decoder {
        JsonDecoder(self.output.clone())
    }
}
impl Encoder for JsonEncoder {
    type Item = String;
    type Error = Status;
    fn encode(&mut self, item: String, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        let message = super::schema::message(self.0.clone(), &item)
            .map_err(|e| Status::invalid_argument(e.user_message()))?;
        message
            .encode(dst)
            .map_err(|_| Status::invalid_argument("Could not encode request"))
    }
}
impl Decoder for JsonDecoder {
    type Item = String;
    type Error = Status;
    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<String>, Status> {
        let message = prost_reflect::DynamicMessage::decode(self.0.clone(), src)
            .map_err(|_| Status::data_loss("Invalid protobuf response"))?;
        let json = serde_json::to_string_pretty(&message)
            .map_err(|_| Status::data_loss("Invalid protobuf JSON"))?;
        if json.len() > MAX_GRPC_MESSAGE_BYTES {
            return Err(Status::resource_exhausted(
                "Decoded JSON exceeds 262144 bytes",
            ));
        }
        Ok(Some(json))
    }
}
