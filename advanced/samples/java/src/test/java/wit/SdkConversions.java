package wit;

import static org.junit.jupiter.api.Assertions.assertThrows;

import com.fasterxml.jackson.core.type.TypeReference;
import io.temporal.api.common.v1.Payload;
import io.temporal.common.converter.DataConverter;
import io.temporal.common.converter.DataConverterException;
import io.temporal.common.converter.DefaultDataConverter;
import io.temporal.internal.nexus.system.SystemNexusConverterContext;
import java.lang.reflect.ParameterizedType;
import java.lang.reflect.Type;
import java.util.function.Supplier;
import org.junit.jupiter.api.function.Executable;

/** Converts values with the SDK data converter, as the SDK does for operation values. */
final class SdkConversions {
  static final DataConverter CONVERTER = DefaultDataConverter.STANDARD_INSTANCE;

  private SdkConversions() {}

  /** Runs an action in the user converter scope that the SDK opens for transfer conversion. */
  static <T> T withUserConverter(Supplier<T> action) {
    return SystemNexusConverterContext.withDataConverter(CONVERTER, action);
  }

  static Payload toPayload(Object value) {
    return withUserConverter(() -> CONVERTER.toPayload(value).get());
  }

  static <T> T fromPayload(Payload payload, Class<T> type) {
    return withUserConverter(() -> CONVERTER.fromPayload(payload, type, type));
  }

  @SuppressWarnings("unchecked")
  static <T> T fromPayload(Payload payload, TypeReference<T> reference) {
    Type type = reference.getType();
    Class<T> raw =
        (Class<T>)
            (type instanceof ParameterizedType ? ((ParameterizedType) type).getRawType() : type);
    return withUserConverter(() -> CONVERTER.fromPayload(payload, raw, type));
  }

  /** Returns the exception from a generated converter. The SDK wraps it in its own exception. */
  static Throwable conversionFailure(Executable action) {
    return assertThrows(DataConverterException.class, action).getCause();
  }
}
