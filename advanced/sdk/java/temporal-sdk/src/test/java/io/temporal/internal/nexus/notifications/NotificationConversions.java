package io.temporal.internal.nexus.notifications;

import static org.junit.Assert.assertThrows;

import com.fasterxml.jackson.core.type.TypeReference;
import io.temporal.api.common.v1.Payload;
import io.temporal.common.converter.DataConverter;
import io.temporal.common.converter.DataConverterException;
import io.temporal.common.converter.DefaultDataConverter;
import io.temporal.internal.nexus.system.SystemNexusConverterContext;
import java.lang.reflect.ParameterizedType;
import java.lang.reflect.Type;
import org.junit.function.ThrowingRunnable;

final class NotificationConversions {
  private static final DataConverter CONVERTER = DefaultDataConverter.STANDARD_INSTANCE;

  private NotificationConversions() {}

  static Payload toPayload(Object value) {
    return SystemNexusConverterContext.withDataConverter(
        CONVERTER, () -> CONVERTER.toPayload(value).get());
  }

  static <T> T fromPayload(Payload payload, Class<T> type) {
    return SystemNexusConverterContext.withDataConverter(
        CONVERTER, () -> CONVERTER.fromPayload(payload, type, type));
  }

  @SuppressWarnings("unchecked")
  static <T> T fromPayload(Payload payload, TypeReference<T> reference) {
    Type type = reference.getType();
    Class<T> raw =
        (Class<T>)
            (type instanceof ParameterizedType ? ((ParameterizedType) type).getRawType() : type);
    return SystemNexusConverterContext.withDataConverter(
        CONVERTER, () -> CONVERTER.fromPayload(payload, raw, type));
  }

  static Throwable conversionFailure(ThrowingRunnable action) {
    return assertThrows(DataConverterException.class, action).getCause();
  }
}
